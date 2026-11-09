//! Fuel per microsecond of a WebAssembly bot on real games, the `fuel_per_us` a season
//! should use for it. Replays frames recorded by the JavaScript worker (`RICO_RECORD`, see
//! runtime/js/bench.mjs): the Start and State bytes are the same in every runtime.
//!
//! ```text
//! cargo run --release -p arena-botrt --example wasm_rate -- <record dir> <bot.wasm> [trials]
//! ```

use std::time::Instant;

use arena_botrt::wasm::WasmRuntime;
use arena_botrt::{Bot, Budget};
use arena_core::{Config, World};
use arena_proto::{Start, State};

const START: u32 = 1;
const STATE: u32 = 2;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(dir), Some(wasm)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: wasm_rate <record dir> <bot.wasm> [trials]");
        std::process::exit(2);
    };
    let trials: usize = args.get(3).and_then(|t| t.parse().ok()).unwrap_or(5);
    let mut games: Vec<(Start, Vec<State>)> = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .expect("record dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "bin"))
        .collect();
    files.sort();
    for f in files {
        let b = std::fs::read(&f).expect("record file");
        let mut open = std::collections::HashMap::new();
        let mut at = 0;
        let word = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        while at + 12 <= b.len() {
            let (len, kind, slot) = (word(at) as usize, word(at + 4), word(at + 8));
            let payload = &b[at + 12..at + 12 + len];
            at += 12 + len;
            match kind {
                START => {
                    games.push((Start::read(payload).expect("start"), Vec::new()));
                    open.insert(slot, games.len() - 1);
                }
                STATE => {
                    if let Some(&g) = open.get(&slot) {
                        games[g].1.push(State::read(payload).expect("state"));
                    }
                }
                _ => {}
            }
        }
    }
    let decisions: usize = games.iter().map(|g| g.1.len()).sum();
    let module = WasmRuntime::new()
        .unwrap()
        .load(&std::fs::read(wasm).expect("wasm file"))
        .expect("module");
    let budget = Budget {
        start: u64::MAX / 4,
        decide: u64::MAX / 4,
    };
    let world = World::new(Config::duel(true), 0);
    let pass = || {
        let (mut ns, mut fuel) = (0u128, 0u64);
        for (start, states) in &games {
            let mut bot = module.instantiate(budget).expect("instance");
            bot.start(start).expect("start");
            for s in states {
                let t0 = Instant::now();
                let d = bot.decide(Some(&world), s).expect("decide");
                ns += t0.elapsed().as_nanos();
                fuel += d.used;
            }
        }
        (ns as f64 / 1000.0, fuel)
    };
    pass(); // warm up
    let mut runs: Vec<(f64, u64)> = (0..trials).map(|_| pass()).collect();
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (us, fuel) = runs[trials / 2];
    println!(
        "{{\"bot\":{:?},\"games\":{},\"decisions\":{decisions},\"us_per_decision\":{:.3},\"fuel_per_decision\":{},\"fuel_per_us\":{:.0},\"trials\":{trials}}}",
        wasm,
        games.len(),
        us / decisions as f64,
        fuel / decisions as u64,
        fuel as f64 / us
    );
}
