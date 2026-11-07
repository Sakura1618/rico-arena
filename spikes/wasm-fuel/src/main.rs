// Throwaway: what fuel metering costs in Wasmtime, and whether fuel use is deterministic.
// Uses the kernel spike as a stand-in for a compiled bot. Usage: wasm-fuel <spike.wasm>
use std::time::Instant;
use wasmtime::{Config, Engine, Instance, Module, Store};

const TICKS: i32 = 2_000_000;

fn run(path: &str, fuel: bool) -> (f64, u64, u64) {
    let mut config = Config::new();
    config.consume_fuel(fuel);
    config.cranelift_nan_canonicalization(true);
    let engine = Engine::new(&config).unwrap();
    let module = Module::from_file(&engine, path).unwrap();
    let mut store = Store::new(&engine, ());
    if fuel {
        store.set_fuel(u64::MAX / 2).unwrap();
    }
    let instance = Instance::new(&mut store, &module, &[]).unwrap();
    let f = instance.get_typed_func::<(i32, i32, i32), i64>(&mut store, "run_hash").unwrap();
    f.call(&mut store, (1, 2, 100_000)).unwrap();
    let before = if fuel { store.get_fuel().unwrap() } else { 0 };
    let start = Instant::now();
    let hash = f.call(&mut store, (42, 2, TICKS)).unwrap() as u64;
    let seconds = start.elapsed().as_secs_f64();
    let used = if fuel { before - store.get_fuel().unwrap() } else { 0 };
    (seconds, used, hash)
}

fn main() {
    let path = std::env::args().nth(1).expect("path to spike.wasm");
    let (plain, _, hash_plain) = run(&path, false);
    let (metered, fuel_a, hash_a) = run(&path, true);
    let (_, fuel_b, hash_b) = run(&path, true);
    println!("no fuel: {:.0} ticks/s", TICKS as f64 / plain);
    println!("fuel   : {:.0} ticks/s", TICKS as f64 / metered);
    println!("overhead {:.1}%", (metered / plain - 1.0) * 100.0);
    println!("fuel used twice: {fuel_a} / {fuel_b}, identical {}", fuel_a == fuel_b);
    println!("fuel per tick: {:.0}", fuel_a as f64 / TICKS as f64);
    println!("hash {hash_plain:016x}, same across runs {}", hash_plain == hash_a && hash_a == hash_b);
}
