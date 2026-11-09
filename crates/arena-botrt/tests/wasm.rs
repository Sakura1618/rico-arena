use arena_botrt::wasm::WasmRuntime;
use arena_botrt::{start_message, state_message, Bot, Budget, Fault};
use arena_core::{Config, World};

const BUDGET: Budget = Budget {
    start: 1_000_000,
    decide: 100_000,
};

/// A bot that logs at start, drives forward and fires, and spins forever on odd ticks.
fn bot_wat(abi: i32, buffer: i32, decide_extra: &str, mv: i32) -> String {
    format!(
        r#"(module
  (import "env" "rico_log" (func $log (param i32 i32)))
  (memory (export "memory") 1)
  (data (i32.const 4096) "hello from wat")
  (func (export "rico_abi") (result i32) i32.const {abi})
  (func (export "rico_buffer") (result i32) i32.const {buffer})
  (func (export "rico_start") (result i32)
    (call $log (i32.const 4096) (i32.const 14))
    i32.const 0)
  (func (export "rico_decide") (result i32)
    {decide_extra}
    (if (i32.and (i32.load (i32.const 1024)) (i32.const 1)) (then (loop $l (br $l))))
    (i32.store16 (i32.const 1024) (i32.const {mv}))
    (i32.store16 (i32.const 1026) (i32.const -512))
    (i32.store8 (i32.const 1028) (i32.const 1))
    i32.const 0))"#
    )
}

fn world() -> World {
    World::new(Config::duel(false), 7)
}

fn decide_at(bot: &mut dyn Bot, w: &World, tick: u32) -> Result<arena_botrt::Decision, Fault> {
    let mut s = state_message(w, false);
    s.tick = tick;
    bot.decide(Some(w), &s)
}

#[test]
fn a_bot_decides_skips_when_out_of_fuel_and_recovers() {
    let rt = WasmRuntime::new().unwrap();
    let module = rt.load(bot_wat(1, 1024, "", 1024).as_bytes()).unwrap();
    let w = world();
    let mut bot = module.instantiate(BUDGET).unwrap();
    bot.start(&start_message(&w, 0, 99, 1000, 100_000)).unwrap();
    assert_eq!(bot.take_log(), "hello from wat\n");

    let d = decide_at(&mut bot, &w, 2).unwrap();
    let a = d.action.expect("decided");
    assert_eq!((a.r#move, a.turn, a.fire), (1024, -512, 1));
    assert!(d.used > 0 && d.used < BUDGET.decide);

    // Odd tick: the bot spins until its fuel runs out; the decision is skipped.
    let d = decide_at(&mut bot, &w, 3).unwrap();
    assert_eq!(d.action, None);
    assert_eq!(d.used, BUDGET.decide);

    // The next call gets a full budget again, and fuel use is exactly repeatable.
    let again = decide_at(&mut bot, &w, 4).unwrap();
    assert!(again.action.is_some());
    let mut other = module.instantiate(BUDGET).unwrap();
    other
        .start(&start_message(&w, 0, 99, 1000, 100_000))
        .unwrap();
    assert_eq!(decide_at(&mut other, &w, 2).unwrap().used, again.used);
}

#[test]
fn faults_are_reported() {
    let rt = WasmRuntime::new().unwrap();
    let w = world();
    let start = start_message(&w, 1, 5, 1000, 100_000);
    let run = |wat: String| -> Result<(), Fault> {
        let module = rt.load(wat.as_bytes()).map_err(Fault::Protocol)?;
        let mut bot = module.instantiate(BUDGET)?;
        bot.start(&start)?;
        decide_at(&mut bot, &w, 2).map(|_| ())
    };
    assert!(matches!(
        run(bot_wat(1, 1024, "unreachable", 0)),
        Err(Fault::Crash(_))
    ));
    assert!(
        matches!(run(bot_wat(2, 1024, "", 0)), Err(Fault::Protocol(m)) if m.contains("protocol 2"))
    );
    assert!(
        matches!(run(bot_wat(1, 65_500, "", 0)), Err(Fault::Protocol(m)) if m.contains("outside memory"))
    );
    assert!(matches!(run(bot_wat(1, 1024, "", 2000)), Err(Fault::Illegal(a)) if a.r#move == 2000));
    let returns_one = bot_wat(1, 1024, "(return (i32.const 1))", 0);
    assert!(matches!(run(returns_one), Err(Fault::Crash(m)) if m.contains("returned 1")));
    let no_decide = r#"(module (memory (export "memory") 1)
        (func (export "rico_abi") (result i32) i32.const 1)
        (func (export "rico_buffer") (result i32) i32.const 0)
        (func (export "rico_start") (result i32) i32.const 0))"#;
    assert!(matches!(run(no_decide.into()), Err(Fault::Protocol(m)) if m.contains("rico_decide")));
}

#[test]
fn memory_growth_is_capped() {
    // Growing past the limit fails inside the bot (memory.grow returns -1) instead of
    // taking the host's memory; the bot reports it by returning the result.
    let wat = r#"(module (memory (export "memory") 1)
        (func (export "rico_abi") (result i32) i32.const 1)
        (func (export "rico_buffer") (result i32) i32.const 0)
        (func (export "rico_start") (result i32) (memory.grow (i32.const 2000)))
        (func (export "rico_decide") (result i32) i32.const 0))"#;
    let rt = WasmRuntime::new().unwrap();
    let mut bot = rt
        .load(wat.as_bytes())
        .unwrap()
        .instantiate(BUDGET)
        .unwrap();
    let w = world();
    let r = bot.start(&start_message(&w, 0, 1, 1000, 100_000));
    assert!(
        matches!(&r, Err(Fault::Crash(m)) if m.contains("returned -1")),
        "{r:?}"
    );
}
