//! Needs Node and `npm ci --prefix runtime/js`; skipped otherwise.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arena_botrt::js::{open, JsConfig, JsHost};
use arena_botrt::{start_message, state_message, Bot, Budget, Fault};
use arena_core::{Config, World};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn host(limit_ms: u64) -> Option<Arc<Mutex<JsHost>>> {
    if !root().join("runtime/js/node_modules/acorn").exists() {
        eprintln!("skipped: run npm ci --prefix runtime/js");
        return None;
    }
    let cfg = JsConfig {
        node: "node".into(),
        worker: root().join("runtime/js/worker.mjs"),
        gas_per_us: 1500,
        heap_mb: 256,
        reply_limit: Duration::from_millis(limit_ms),
    };
    JsHost::spawn(&cfg).ok().map(|h| Arc::new(Mutex::new(h)))
}

fn bot_file(name: &str, source: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("rico-botrt-js-test");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, source).unwrap();
    p
}

const BUDGET: Budget = Budget {
    start: 150_000_000,
    decide: 1_500_000,
};

#[test]
fn a_javascript_bot_plays_and_a_stuck_worker_is_killed() {
    let Some(h) = host(1500) else { return };
    let world = World::new(Config::duel(false), 3);
    let path = bot_file(
        "steady.js",
        "function decide(s) { return { move: 1024, turn: s.tanks.length * 10, fire: true }; }",
    );
    let mut bot = open(&h, &path, BUDGET).unwrap();
    bot.start(&start_message(&world, 0, 9, 1000, 100_000))
        .unwrap();
    let d = bot
        .decide(Some(&world), &state_message(&world, false))
        .unwrap();
    let a = d.action.unwrap();
    assert_eq!((a.r#move, a.turn, a.fire), (1024, 20, 1));
    assert!(d.used > 0);

    // Built-in work the meter cannot see: the host stops waiting and kills the worker.
    let slow = bot_file(
        "slow.js",
        "function decide() { /^(a+)+$/.test('a'.repeat(30) + '!'); return {}; }",
    );
    let mut slow = open(&h, &slow, BUDGET).unwrap();
    slow.start(&start_message(&world, 1, 9, 1000, 100_000))
        .unwrap();
    let r = slow.decide(Some(&world), &state_message(&world, false));
    assert!(
        matches!(&r, Err(Fault::Crash(m)) if m.contains("no reply")),
        "{r:?}"
    );
    assert!(h.lock().unwrap().is_dead());
    // The other bot on that worker now fails too; the league replaces dead workers.
    assert!(bot
        .decide(Some(&world), &state_message(&world, false))
        .is_err());
}

#[test]
fn load_errors_are_protocol_faults() {
    let Some(h) = host(5000) else { return };
    let bad = bot_file("bad.js", "function decide( { return 1 }");
    assert!(matches!(open(&h, &bad, BUDGET), Err(Fault::Protocol(m)) if m.contains("syntax")));
    let reserved = bot_file(
        "reserved.js",
        "let __gas = 0; function decide() { return {}; }",
    );
    assert!(
        matches!(open(&h, &reserved, BUDGET), Err(Fault::Protocol(m)) if m.contains("reserved"))
    );
}

#[test]
fn the_worker_runs_under_the_permission_model() {
    let Some(h) = host(5000) else { return };
    // bots arrive as source: a bot outside every readable directory still loads
    let path = bot_file(
        "outside.js",
        "function decide(s) { return { move: 512, turn: 0, fire: false }; }",
    );
    let world = World::new(Config::duel(false), 3);
    let mut bot = open(&h, &path, BUDGET).unwrap();
    bot.start(&start_message(&world, 0, 9, 1000, 100_000))
        .unwrap();
    let d = bot
        .decide(Some(&world), &state_message(&world, false))
        .unwrap();
    assert_eq!(d.action.unwrap().r#move, 512);
    // the process itself can read no file outside its own, nor start one
    let probe = h.lock().unwrap().probe().unwrap();
    if arena_botrt::js::permission_flag("node").is_none() {
        eprintln!("this Node has no permission model: {probe}");
        return;
    }
    assert_eq!(
        probe,
        r#"{"permission":true,"readTemp":false,"childProcess":false}"#
    );
}
