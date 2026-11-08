//! Needs the Rust baseline bot built for wasm32 (see sdk/rust/Cargo.toml); skipped otherwise.
use arena_botrt::builtin::Builtin;
use arena_botrt::wasm::WasmRuntime;
use arena_botrt::{Bot, Budget};
use arena_core::{round_seed, Config};
use arena_league::game::{play, Announced};
use arena_replay::Replay;

const WASM: &str = "../../sdk/rust/target/wasm32-unknown-unknown/release/basic_bot.wasm";

#[test]
fn rust_baseline_plays_the_builtin_bot() {
    let Ok(bytes) = std::fs::read(WASM) else {
        eprintln!("skipped: {WASM} not built");
        return;
    };
    let module = WasmRuntime::new().unwrap().load(&bytes).unwrap();
    let budget = Budget {
        start: 2_400_000_000,
        decide: 24_000_000,
    };
    let (mut wins, mut losses, mut draws, mut kills) = (0, 0, 0, 0);
    let mut max_fuel = 0;
    for g in 0..40u32 {
        let swap = g % 2 == 1;
        let wasm: Box<dyn Bot> = Box::new(module.instantiate(budget).unwrap());
        let builtin: Box<dyn Bot> = Box::new(Builtin::new());
        let mut bots = if swap {
            vec![builtin, wasm]
        } else {
            vec![wasm, builtin]
        };
        let rs = round_seed(77, g / 2);
        let labels = vec!["a".to_string(), "b".to_string()];
        let rec = play(
            g,
            Config::duel(true),
            rs,
            vec![0, 1],
            labels,
            &mut bots,
            Announced {
                decide_us: 1000,
                start_us: 100_000,
            },
        );
        assert!(rec.faults.is_empty(), "{:?}", rec.faults);
        Replay::decode(&rec.replay).unwrap().verify().unwrap();
        let me = swap as usize;
        kills += rec.stats[me].kills;
        max_fuel = max_fuel.max(rec.stats[me].used_max);
        match rec.outcome {
            -1 => draws += 1,
            o if o as usize == me => wins += 1,
            _ => losses += 1,
        }
    }
    eprintln!("rust baseline vs builtin: {wins} wins {draws} draws {losses} losses, {kills} kills, max fuel {max_fuel}");
    assert!(kills > 5, "the baseline should hit something");
}
