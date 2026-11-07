// Prints only the determinism hashes, so different compiler settings can be compared.
include!("sim.rs");

fn main() {
    for (seed, players) in [(42u64, 2usize), (42, 4), (7, 2), (7, 4)] {
        println!("hash seed={seed} players={players} ticks=5000000 -> {:016x}", run_fixed(seed, players, 5_000_000));
    }
}
