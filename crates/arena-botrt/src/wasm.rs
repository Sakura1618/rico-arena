//! WebAssembly bots under Wasmtime, metered with fuel.
//!
//! A bot module exports:
//!
//! | export | type | meaning |
//! | --- | --- | --- |
//! | `memory` | memory | its linear memory |
//! | `rico_abi` | `() -> i32` | the protocol version it was built for (`API_VERSION`) |
//! | `rico_buffer` | `() -> i32` | address of a buffer of at least `State::SIZE` bytes |
//! | `rico_start` | `() -> i32` | read the `Start` message from the buffer; 0 = ok |
//! | `rico_decide` | `() -> i32` | read the `State` message, write the `Action` over it; 0 = ok |
//!
//! It may import `env.rico_log(ptr: i32, len: i32)` to leave diagnostic text (at most
//! `LOG_MAX` bytes per call, 64 KiB per game). Nothing else is provided: no WASI, no clock.
//! Fuel is refilled to the budget before every call; running out skips that decision.
//! Floating point NaNs are canonicalized and relaxed SIMD and threads are off, so a module
//! computes the same results on every machine.

use std::sync::Arc;

use arena_core::World;
use arena_proto::{Action, Start, State, API_VERSION, LOG_MAX};
use wasmtime::{
    Caller, Config, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, Trap,
    TypedFunc,
};

use crate::{action_input, Bot, Budget, Decision, Fault};

/// Linear memory a bot may grow to.
pub const MEMORY_LIMIT: usize = 64 << 20;
/// Diagnostic text kept per game.
pub const LOG_LIMIT: usize = 64 << 10;

/// The shared engine: one per process, cheap to clone.
#[derive(Clone)]
pub struct WasmRuntime {
    engine: Engine,
}

impl WasmRuntime {
    pub fn new() -> Result<WasmRuntime, String> {
        let mut c = Config::new();
        c.consume_fuel(true);
        c.cranelift_nan_canonicalization(true);
        // Threads stay off: the `threads` feature of wasmtime is not enabled.
        c.wasm_relaxed_simd(false);
        Engine::new(&c)
            .map(|engine| WasmRuntime { engine })
            .map_err(|e| e.to_string())
    }

    /// Compiles a module (binary or text format) once; instances share the compiled code.
    pub fn load(&self, bytes: &[u8]) -> Result<WasmModule, String> {
        let module = Module::new(&self.engine, bytes).map_err(|e| format!("{e:#}"))?;
        Ok(WasmModule {
            engine: self.engine.clone(),
            module: Arc::new(module),
        })
    }
}

/// A compiled bot module.
#[derive(Clone)]
pub struct WasmModule {
    engine: Engine,
    module: Arc<Module>,
}

struct Host {
    limits: StoreLimits,
    log: String,
}

/// One instance of a bot module, playing one game.
pub struct WasmBot {
    store: Store<Host>,
    memory: Memory,
    buffer: usize,
    start_fn: TypedFunc<(), i32>,
    decide_fn: TypedFunc<(), i32>,
    budget: Budget,
}

fn crash(e: wasmtime::Error) -> Fault {
    Fault::Crash(format!("{e:#}"))
}

impl WasmModule {
    /// A fresh instance. Running the module's own start section counts against
    /// `budget.start`; failing there, or a missing export, is a fault.
    pub fn instantiate(&self, budget: Budget) -> Result<WasmBot, Fault> {
        let host = Host {
            limits: StoreLimitsBuilder::new()
                .memory_size(MEMORY_LIMIT)
                .memories(1)
                .tables(4)
                .table_elements(100_000)
                .instances(1)
                .build(),
            log: String::new(),
        };
        let mut store = Store::new(&self.engine, host);
        store.limiter(|h| &mut h.limits);
        store.set_fuel(budget.start).map_err(crash)?;
        let mut linker = Linker::new(&self.engine);
        linker
            .func_wrap(
                "env",
                "rico_log",
                |mut caller: Caller<'_, Host>, ptr: i32, len: i32| {
                    let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory())
                    else {
                        return;
                    };
                    let (start, len) = (ptr as u32 as usize, (len as u32 as usize).min(LOG_MAX));
                    let (data, host) = mem.data_and_store_mut(&mut caller);
                    if let Some(bytes) = data.get(start..start.saturating_add(len)) {
                        if host.log.len() + bytes.len() < LOG_LIMIT {
                            host.log.push_str(&String::from_utf8_lossy(bytes));
                            host.log.push('\n');
                        }
                    }
                },
            )
            .map_err(crash)?;
        let instance = linker.instantiate(&mut store, &self.module).map_err(|e| {
            match e.downcast_ref::<Trap>() {
                Some(_) => crash(e),
                None => Fault::Protocol(format!("{e:#}")),
            }
        })?;
        let missing = |name: &str| Fault::Protocol(format!("missing or mistyped export `{name}`"));
        let memory = instance
            .get_memory(&mut store, "memory")
            .ok_or_else(|| missing("memory"))?;
        let abi = instance
            .get_typed_func::<(), i32>(&mut store, "rico_abi")
            .map_err(|_| missing("rico_abi"))?;
        let buffer_fn = instance
            .get_typed_func::<(), i32>(&mut store, "rico_buffer")
            .map_err(|_| missing("rico_buffer"))?;
        let start_fn = instance
            .get_typed_func::<(), i32>(&mut store, "rico_start")
            .map_err(|_| missing("rico_start"))?;
        let decide_fn = instance
            .get_typed_func::<(), i32>(&mut store, "rico_decide")
            .map_err(|_| missing("rico_decide"))?;
        let version = abi.call(&mut store, ()).map_err(crash)?;
        if version as u32 != API_VERSION {
            return Err(Fault::Protocol(format!(
                "built for protocol {version}, host speaks {API_VERSION}"
            )));
        }
        let buffer = buffer_fn.call(&mut store, ()).map_err(crash)? as u32 as usize;
        let bot = WasmBot {
            store,
            memory,
            buffer,
            start_fn,
            decide_fn,
            budget,
        };
        bot.check_buffer()?;
        Ok(bot)
    }
}

impl WasmBot {
    fn check_buffer(&self) -> Result<(), Fault> {
        let need = Start::SIZE.max(State::SIZE);
        let size = self.memory.data_size(&self.store);
        match self.buffer.checked_add(need) {
            Some(end) if end <= size => Ok(()),
            _ => Err(Fault::Protocol(format!(
                "rico_buffer {:#x} + {need} bytes lies outside memory ({size} bytes)",
                self.buffer
            ))),
        }
    }

    /// Writes `bytes` to the buffer, refills fuel and calls `f`. `Ok(None)` = out of fuel.
    fn call(&mut self, bytes: &[u8], fuel: u64, start: bool) -> Result<Option<u64>, Fault> {
        self.check_buffer()?;
        let at = self.buffer;
        self.memory.data_mut(&mut self.store)[at..at + bytes.len()].copy_from_slice(bytes);
        self.store.set_fuel(fuel).map_err(crash)?;
        let f = if start {
            &self.start_fn
        } else {
            &self.decide_fn
        };
        let result = f.call(&mut self.store, ());
        let used = fuel - self.store.get_fuel().unwrap_or(0);
        match result {
            Ok(0) => Ok(Some(used)),
            Ok(code) => Err(Fault::Crash(format!(
                "{} returned {code}",
                if start { "rico_start" } else { "rico_decide" }
            ))),
            Err(e) if e.downcast_ref::<Trap>() == Some(&Trap::OutOfFuel) => Ok(None),
            Err(e) => Err(crash(e)),
        }
    }
}

impl Bot for WasmBot {
    fn start(&mut self, start: &Start) -> Result<Decision, Fault> {
        let mut bytes = [0u8; Start::SIZE];
        start.write(&mut bytes);
        let fuel = self.budget.start;
        let used = self.call(&bytes, fuel, true)?;
        Ok(Decision {
            action: None,
            used: used.unwrap_or(fuel),
        })
    }

    fn decide(&mut self, _world: &World, state: &State) -> Result<Decision, Fault> {
        let mut bytes = [0u8; State::SIZE];
        state.write(&mut bytes);
        let fuel = self.budget.decide;
        let Some(used) = self.call(&bytes, fuel, false)? else {
            return Ok(Decision {
                action: None,
                used: fuel,
            });
        };
        self.check_buffer()?;
        let at = self.buffer;
        let data = self.memory.data(&self.store);
        let action = Action::read(&data[at..at + Action::SIZE])
            .ok_or_else(|| Fault::Protocol("short action".into()))?;
        action_input(&action)?;
        Ok(Decision {
            action: Some(action),
            used,
        })
    }

    fn take_log(&mut self) -> String {
        std::mem::take(&mut self.store.data_mut().log)
    }
}
