use arena_core::params as k;
use arena_core::world::{Mode, Phase, MAX_BULLETS, MAX_TANKS};
use arena_proto::*;

fn sample_state() -> State {
    let mut s = State {
        tick: 1234,
        play_ticks: 1078,
        overtime_ticks: 0,
        timer: 0,
        phase: phase::PLAYING,
        players: 2,
        bullet_count: 3,
        skipped: 1,
        ..State::default()
    };
    for (i, t) in s.tanks.iter_mut().enumerate() {
        let i = i as i32;
        *t = Tank {
            x: -7 - i,
            y: 1 << (20 + i),
            score: -i,
            angle: 65535 - i as u16,
            respawn: 3,
            alive: 1,
            side: i as u8,
            shield: 7,
            held: [1, 6, 0],
            ammo: [5, 3, 0],
            gun: 300,
            ..Tank::default()
        };
    }
    for (i, b) in s.bullets.iter_mut().enumerate() {
        *b = Bullet {
            id: 1000 + i as u32,
            x: i as i32 * 3,
            y: -(i as i32),
            vx: 31_457,
            vy: -31_457,
            life: 600 - i as u16,
            owner: (i % 4) as u8,
            armed: (i % 2) as u8,
            kind: (i % 7) as u8,
            heading: 40_000,
            ..Bullet::default()
        };
    }
    s
}

#[test]
fn messages_round_trip_through_bytes() {
    let s = sample_state();
    let mut buf = [0u8; State::SIZE];
    s.write(&mut buf);
    assert_eq!(State::read(&buf), Some(s));
    assert_eq!(State::read(&buf[..State::SIZE - 1]), None);

    let a = Action {
        r#move: -1024,
        turn: 512,
        fire: 1,
        special: 0,
        _pad0: 0,
    };
    let mut buf = [0u8; Action::SIZE];
    a.write(&mut buf);
    assert_eq!(buf[..2], (-1024i16).to_le_bytes());
    assert_eq!(Action::read(&buf), Some(a));

    let st = Start {
        api_version: API_VERSION,
        rules_hash: u64::MAX - 5,
        seed: 0x0123_4567_89ab_cdef,
        cols: 8,
        rows: 5,
        hwall: [0xffff_0001; 17],
        ..Start::default()
    };
    let mut buf = [0u8; Start::SIZE];
    st.write(&mut buf);
    assert_eq!(Start::read(&buf), Some(st));
    // Fields sit at the offsets the schema promises.
    assert_eq!(buf[8..16], (u64::MAX - 5).to_le_bytes());
    assert_eq!(buf[28..32], 8i32.to_le_bytes());
}

#[test]
fn json_debug_form_names_every_field_but_padding() {
    let mut out = String::new();
    sample_state().write_json(&mut out).unwrap();
    assert!(
        out.starts_with("{\"tick\":1234,") && out.ends_with("]}"),
        "{out}"
    );
    assert!(out.contains("\"skipped\":1") && !out.contains("_pad"));
    assert_eq!(out.matches("\"armed\"").count(), MAX_BULLETS);
    let mut out = String::new();
    Action::default().write_json(&mut out).unwrap();
    assert_eq!(out, "{\"move\":0,\"turn\":0,\"fire\":0,\"special\":0}");
}

#[test]
fn generated_constants_match_the_kernel() {
    assert_eq!(MAX_TANKS, arena_proto::MAX_TANKS);
    assert_eq!(MAX_BULLETS, arena_proto::MAX_BULLETS);
    assert_eq!(arena_core::map::MAX_COLS as usize, arena_proto::MAX_COLS);
    assert_eq!(arena_core::map::MAX_ROWS as usize, arena_proto::MAX_ROWS);
    assert_eq!(Mode::Duel as u8, mode::DUEL);
    assert_eq!(Mode::FreeForAll as u8, mode::FREE_FOR_ALL);
    assert_eq!(Mode::Teams as u8, mode::TEAMS);
    assert_eq!(Mode::Deathmatch as u8, mode::DEATHMATCH);
    for (p, code) in [
        (Phase::Countdown, phase::COUNTDOWN),
        (Phase::Playing, phase::PLAYING),
        (Phase::EndDelay, phase::END_DELAY),
        (Phase::Overtime, phase::OVERTIME),
        (Phase::Over, phase::OVER),
    ] {
        assert_eq!(p as u8, code);
    }
    let p = (
        params::CELL,
        params::AI_DECISION_TICKS,
        params::TANK_FORWARD_SPEED,
        params::TANK_TURN_RATE,
        params::BULLET_SPEED,
        params::BULLET_RADIUS,
        params::BULLET_LIFETIME,
        params::BULLET_ARM_CLEARANCE,
        params::ROUND_COUNTDOWN,
        params::MAP_COLS_DUEL,
    );
    let want = (
        k::CELL,
        k::AI_DECISION_TICKS,
        k::FORWARD_SPEED,
        k::TURN_RATE,
        k::BULLET_SPEED,
        k::BULLET_RADIUS,
        k::BULLET_LIFETIME,
        k::ARM_CLEARANCE,
        k::COUNTDOWN,
        k::COLS_DUEL,
    );
    assert_eq!(p, want);
    assert_eq!(params::INPUT_LEVELS, k::INPUT_LEVELS);
}

#[test]
fn frame_headers_round_trip() {
    let mut b = [0u8; FRAME_HEADER];
    write_frame_header(&mut b, frame_kind::STATE, State::SIZE);
    assert_eq!(read_frame_header(&b), (frame_kind::STATE, State::SIZE));
}
