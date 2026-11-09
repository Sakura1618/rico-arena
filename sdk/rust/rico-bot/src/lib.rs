//! Write a RicoArena bot in Rust.
//!
//! Implement [`Bot`] and hand the type to [`export_bot!`]; build the crate as a `cdylib`
//! for `wasm32-unknown-unknown`. The league runs the module under Wasmtime with a fuel
//! budget per decision: a decision that runs out of fuel is skipped and the previous
//! action holds (`State::skipped` tells the bot afterwards).
//!
//! ```ignore
//! #![no_std]
//! use rico_bot::{Action, Bot, Start, State};
//! struct Idle;
//! impl Bot for Idle {
//!     fn start(_: &Start) -> Self { Idle }
//!     fn decide(&mut self, _: &State) -> Action { Action::default() }
//! }
//! rico_bot::export_bot!(Idle);
//! ```
//!
//! The geometry the kernel uses comes along: [`map_of`] turns the start message into a
//! [`Map`], and [`nav`], [`los`] and [`angle`] are the built-in bot's own path finding,
//! line-of-sight and integer angle helpers.

#![no_std]

pub use arena_ai::{angle, los, nav};
pub use arena_core::map::Map;
pub use arena_proto as proto;
pub use arena_proto::{mode, params, phase, Action, Bullet, Start, State, Tank, API_VERSION};

/// A bot: built from the start message of a game, then asked for one action per decision.
pub trait Bot: Sized {
    fn start(start: &Start) -> Self;
    fn decide(&mut self, state: &State) -> Action;
}

/// The map of the game.
pub fn map_of(start: &Start) -> Map {
    Map {
        cols: start.cols,
        rows: start.rows,
        active: start.active,
        hwall: start.hwall,
        vwall: start.vwall,
    }
}

/// An action from plain values: move and turn are clamped to ±1024.
pub fn action(mv: i32, turn: i32, fire: bool) -> Action {
    Action {
        r#move: mv.clamp(-1024, 1024) as i16,
        turn: turn.clamp(-1024, 1024) as i16,
        fire: fire as u8,
        special: 0,
        _pad0: 0,
    }
}

/// Bytes of the message buffer shared with the host.
pub const BUFFER_SIZE: usize = 12_288;
const _: () = assert!(BUFFER_SIZE >= Start::SIZE && BUFFER_SIZE >= State::SIZE);

/// The message buffer: the host writes `Start` and `State` here, the bot its `Action`.
#[repr(C, align(8))]
pub struct Buffer(pub [u8; BUFFER_SIZE]);

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
extern "C" {
    fn rico_log(ptr: i32, len: i32);
}

/// Leaves a line of diagnostic text in the game log (at most 256 bytes are kept).
pub fn log(text: &str) {
    #[cfg(target_arch = "wasm32")]
    #[allow(unsafe_code)]
    // SAFETY: the host only reads `len` bytes at `ptr` from this module's memory.
    unsafe {
        rico_log(text.as_ptr() as i32, text.len() as i32)
    };
    #[cfg(not(target_arch = "wasm32"))]
    let _ = text;
}

#[cfg(all(target_arch = "wasm32", not(test)))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    // A trap: the league records a crash and the bot loses the game.
    core::arch::wasm32::unreachable()
}

/// Exports the module interface the league expects for the given [`Bot`] type.
#[macro_export]
macro_rules! export_bot {
    ($bot:ty) => {
        #[allow(unsafe_code)]
        mod __rico_bot_exports {
            use super::*;
            use $crate::Bot as _;

            static mut BUFFER: $crate::Buffer = $crate::Buffer([0; $crate::BUFFER_SIZE]);
            static mut BOT: Option<$bot> = None;

            fn buffer() -> &'static mut [u8; $crate::BUFFER_SIZE] {
                // SAFETY: a wasm32 bot runs on one thread and the host never re-enters it,
                // so no other reference to the buffer is alive.
                unsafe { &mut (*core::ptr::addr_of_mut!(BUFFER)).0 }
            }

            fn bot() -> &'static mut Option<$bot> {
                // SAFETY: as for `buffer`.
                unsafe { &mut *core::ptr::addr_of_mut!(BOT) }
            }

            #[no_mangle]
            pub extern "C" fn rico_abi() -> i32 {
                $crate::API_VERSION as i32
            }

            #[no_mangle]
            pub extern "C" fn rico_buffer() -> i32 {
                buffer().as_ptr() as usize as i32
            }

            #[no_mangle]
            pub extern "C" fn rico_start() -> i32 {
                let Some(start) = $crate::Start::read(buffer()) else {
                    return 1;
                };
                *bot() = Some(<$bot as $crate::Bot>::start(&start));
                0
            }

            #[no_mangle]
            pub extern "C" fn rico_decide() -> i32 {
                let Some(state) = $crate::State::read(buffer()) else {
                    return 1;
                };
                let Some(b) = bot().as_mut() else {
                    return 2;
                };
                let action = b.decide(&state);
                action.write(buffer());
                0
            }
        }
    };
}
