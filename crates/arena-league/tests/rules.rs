//! League rules that do not need a built bot: a start over budget sits the game out, and
//! the report scores forfeits and shared first places as draws.
use arena_botrt::builtin::Builtin;
use arena_botrt::wasm::WasmRuntime;
use arena_botrt::{Bot, Budget};
use arena_core::Config;
use arena_league::game::{play, Announced, GameRecord, SeatStats};
use arena_league::report;
use arena_league::season::SeasonConfig;
use arena_replay::Replay;

/// A bot whose start never returns, and whose decide would drive forward if it were called.
const STUCK_AT_START: &str = r#"(module
  (memory (export "memory") 1)
  (func (export "rico_abi") (result i32) i32.const 2)
  (func (export "rico_buffer") (result i32) i32.const 1024)
  (func (export "rico_start") (result i32) (loop $l (br $l)) i32.const 0)
  (func (export "rico_decide") (result i32)
    (i32.store16 (i32.const 1024) (i32.const 1024))
    (i32.store16 (i32.const 1026) (i32.const 0))
    (i32.store8 (i32.const 1028) (i32.const 1))
    i32.const 0))"#;

#[test]
fn a_start_over_budget_sits_the_game_out_without_losing_by_fault() {
    let module = WasmRuntime::new()
        .unwrap()
        .load(STUCK_AT_START.as_bytes())
        .unwrap();
    let budget = Budget {
        start: 100_000,
        decide: 100_000,
    };
    let mut bots: Vec<Box<dyn Bot>> = vec![
        Box::new(module.instantiate(budget).unwrap()),
        Box::new(Builtin::new()),
    ];
    let rec = play(
        0,
        Config::duel(true),
        11,
        vec![0, 1],
        vec!["stuck".into(), "builtin".into()],
        &mut bots,
        Announced {
            decide_us: 1000,
            start_us: 100_000,
        },
    );
    assert!(rec.faults.is_empty(), "{:?}", rec.faults);
    let s = &rec.stats[0];
    assert!(s.decisions > 0);
    assert_eq!(s.skipped, s.decisions, "never asked to decide");
    assert_eq!((s.fired, s.used_total), (0, 0));
    let replay = Replay::decode(&rec.replay).unwrap();
    assert!(replay.decisions.iter().all(|d| d[0] == Default::default()));
    replay.verify().unwrap();
}

fn record(index: u32, mode: &'static str, entrants: Vec<usize>, ranks: Vec<u32>) -> GameRecord {
    let n = entrants.len();
    GameRecord {
        index,
        mode,
        players: n as u8,
        symmetric: true,
        weapons: false,
        seed: index as u64,
        sides: (0..n as u8).collect(),
        entrants,
        outcome: -2,
        faults: Vec::new(),
        ranks,
        ticks: 0,
        play_ticks: 0,
        stats: vec![SeatStats::default(); n],
        logs: Vec::new(),
        replay: Vec::new(),
    }
}

#[test]
fn the_report_scores_double_forfeits_without_a_winner_and_shared_firsts_as_draws() {
    let cfg: SeasonConfig = serde_json::from_str(
        r#"{"name": "t", "seed": 1, "bots": [
            {"id": "a", "runtime": "builtin"}, {"id": "b", "runtime": "builtin"},
            {"id": "c", "runtime": "builtin"}, {"id": "d", "runtime": "builtin"}]}"#,
    )
    .unwrap();
    let games = vec![
        // Both seats forfeit: a loss for each, and no rating information (scored 0.5), not
        // a win for seat 1.
        record(0, "duel", vec![0, 1], vec![1, 1]),
        // A plain win for seat 1.
        record(1, "duel", vec![0, 1], vec![1, 0]),
        // Two tanks share first place: both draw; the free-for-all stays out of 1v1 counts.
        record(2, "ffa", vec![0, 1, 2, 3], vec![0, 0, 2, 3]),
        record(3, "ffa", vec![0, 1, 2, 3], vec![3, 0, 1, 2]),
    ];
    let r = report::build(&cfg, &games, 1.0, 1);
    let (a, b) = (&r.bots[0], &r.bots[1]);
    assert_eq!(
        (a.duel.games, a.duel.wins, a.duel.draws, a.duel.losses),
        (2, 0, 0, 2)
    );
    assert_eq!(
        (b.duel.games, b.duel.wins, b.duel.draws, b.duel.losses),
        (2, 1, 0, 1)
    );
    assert_eq!(r.head_to_head[0][1], (0.25, 2));
    assert_eq!(r.head_to_head[1][0], (0.75, 2));
    assert_eq!(
        (
            a.ffa_results.wins,
            a.ffa_results.draws,
            a.ffa_results.losses
        ),
        (0, 1, 1)
    );
    assert_eq!((b.ffa_results.wins, b.ffa_results.draws), (1, 1));
    assert_eq!(a.games, 4);
}
