// WASM entry for the spike: same sim.rs, exported for a Node harness to compare hashes and speed.
include!("sim.rs");

#[no_mangle]
pub extern "C" fn run_hash(seed: u32, players: u32, ticks: u32) -> u64 {
    run_fixed(seed as u64, players as usize, ticks as u64)
}
