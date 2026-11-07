// Native harness for the spike: throughput across thread counts, plus determinism hashes.
include!("sim.rs");

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const ENVS: usize = 256;

fn bench(players: usize, threads: usize, secs: f64, with_obs: bool) -> (f64, f64, f64, f64) {
    let stop = Arc::new(AtomicBool::new(false));
    let ticks = Arc::new(AtomicU64::new(0));
    let steps = Arc::new(AtomicU64::new(0));
    let eps = Arc::new(AtomicU64::new(0));
    let trig = make_trig();
    let start = Instant::now();
    let mut handles = vec![];
    for th in 0..threads {
        let (stop, ticks, steps, eps) = (stop.clone(), ticks.clone(), steps.clone(), eps.clone());
        handles.push(std::thread::spawn(move || {
            let mut envs: Vec<World> = (0..ENVS).map(|i| World::new((th * ENVS + i + 1) as u64, players, trig)).collect();
            let mut obs = vec![0f32; ENVS * MAXT * OBS];
            let (mut t, mut a) = (0u64, 0u64);
            while !stop.load(Ordering::Relaxed) {
                for (e, w) in envs.iter_mut().enumerate() {
                    w.decide();
                    w.step();
                    w.step();
                    t += 2;
                    for i in 0..players {
                        if w.tanks[i].alive {
                            a += 1;
                            if with_obs {
                                let base = (e * MAXT + i) * OBS;
                                w.observe(i, &mut obs[base..base + OBS]);
                            }
                        }
                    }
                }
            }
            let sink: f32 = obs.iter().step_by(4099).sum();
            ticks.fetch_add(t, Ordering::Relaxed);
            steps.fetch_add(a, Ordering::Relaxed);
            eps.fetch_add(envs.iter().map(|w| w.episodes).sum::<u64>() + (sink as u64 & 0), Ordering::Relaxed);
        }));
    }
    std::thread::sleep(Duration::from_secs_f64(secs));
    stop.store(true, Ordering::Relaxed);
    for h in handles { h.join().unwrap(); }
    let el = start.elapsed().as_secs_f64();
    let t = ticks.load(Ordering::Relaxed) as f64;
    let s = steps.load(Ordering::Relaxed) as f64;
    let e = eps.load(Ordering::Relaxed) as f64;
    (t / el, s / el, 1e9 * el * threads as f64 / t, t / e.max(1.0))
}

fn main() {
    for (seed, players) in [(42u64, 2usize), (42, 4), (7, 2), (7, 4)] {
        println!("hash seed={seed} players={players} ticks=5000000 -> {:016x}", run_fixed(seed, players, 5_000_000));
    }
    println!("{:>7} {:>7} {:>5} {:>15} {:>17} {:>10} {:>12}", "players", "threads", "obs", "ticks/s", "agent-steps/s", "ns/tick", "avg-episode");
    for &players in &[2usize, 4] {
        for &with_obs in &[false, true] {
            for &threads in &[1usize, 8, 16] {
                let (t, s, ns, ep) = bench(players, threads, 3.0, with_obs);
                println!("{:>7} {:>7} {:>5} {:>15.0} {:>17.0} {:>10.1} {:>12.0}", players, threads, with_obs, t, s, ns, ep);
            }
        }
    }
}
