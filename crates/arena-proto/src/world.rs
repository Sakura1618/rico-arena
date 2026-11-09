//! Messages built from a kernel [`World`] (feature `world`): what a host sends a bot.

use arena_core::world::{Input, Phase, World, MAX_BULLETS, MAX_CRATES, MAX_MINES, MAX_TANKS};
use arena_core::{KERNEL_VERSION, RULES_HASH};

use crate::{Action, Bullet, Crate, Mine, Start, State, Tank, API_VERSION};

/// The start message for `seat` of `world`.
pub fn start_message(
    world: &World,
    seat: usize,
    seed: u64,
    decide_us: u32,
    start_us: u32,
) -> Start {
    let map = world.map();
    let config = world.config();
    let mut active = [0u32; 16];
    let mut hwall = [0u32; 17];
    let mut vwall = [0u32; 16];
    active.copy_from_slice(&map.active);
    hwall.copy_from_slice(&map.hwall);
    vwall.copy_from_slice(&map.vwall);
    Start {
        api_version: API_VERSION,
        kernel_version: KERNEL_VERSION,
        rules_hash: RULES_HASH,
        seed,
        mode: config.mode as u8,
        players: config.players,
        seat: seat as u8,
        side: world.tanks()[seat].side,
        cols: map.cols,
        rows: map.rows,
        active,
        hwall,
        vwall,
        decide_budget_us: decide_us,
        start_budget_us: start_us,
        weapons: config.weapons as u8,
        _pad0: 0,
        _pad1: 0,
        _pad2: 0,
    }
}

/// The visible state of `world` (R-AI-003). `skipped` reports the bot's previous decision.
/// `state` as the bot in `seat` receives it: other tanks' uses left and weapon timers
/// are not on screen and are zeroed; stored weapons and shields stay (R-AI-003).
pub fn for_seat(mut state: State, seat: usize) -> State {
    for (i, t) in state.tanks.iter_mut().enumerate() {
        if i != seat {
            t.ammo = [0; 3];
            t.cooldown = 0;
            t.gun = 0;
            t.burst = 0;
            t.freeze = 0;
        }
    }
    state
}

pub fn state_message(world: &World, skipped: bool) -> State {
    let mut tanks = [Tank::default(); MAX_TANKS];
    for (out, t) in tanks.iter_mut().zip(world.tanks()) {
        *out = Tank {
            x: t.x,
            y: t.y,
            score: t.score,
            angle: t.angle,
            respawn: t.respawn,
            alive: t.alive as u8,
            side: t.side,
            shield: t.arms.shield,
            held: t.arms.held,
            freeze: t.arms.freeze,
            ammo: t.arms.ammo,
            cooldown: t.arms.cooldown,
            gun: t.arms.gun,
            burst: t.arms.burst,
            _pad0: 0,
        };
    }
    let mut bullets = [Bullet::default(); MAX_BULLETS];
    let live = world.bullets();
    for (out, b) in bullets.iter_mut().zip(live) {
        *out = Bullet {
            id: b.id,
            x: b.x,
            y: b.y,
            vx: b.vx,
            vy: b.vy,
            life: b.life,
            owner: b.owner,
            armed: b.armed as u8,
            kind: b.kind,
            _pad0: 0,
            heading: b.heading,
        };
    }
    let mut crates = [Crate::default(); MAX_CRATES];
    for (out, c) in crates.iter_mut().zip(world.crates()) {
        *out = Crate {
            col: c.col,
            row: c.row,
            weapon: c.weapon,
            _pad0: 0,
        };
    }
    // Hidden mines stay hidden (R-AI-003).
    let mut mines = [Mine::default(); MAX_MINES];
    let mut mine_count = 0;
    for m in world.mines().iter().filter(|m| m.visible()) {
        mines[mine_count] = Mine {
            id: m.id,
            x: m.x,
            y: m.y,
            owner: m.owner,
            state: m.state,
            _pad0: 0,
        };
        mine_count += 1;
    }
    State {
        tick: world.tick(),
        play_ticks: world.play_ticks(),
        overtime_ticks: world.overtime_ticks(),
        timer: world.timer(),
        phase: world.phase() as u8,
        players: world.players() as u8,
        skipped: skipped as u8,
        crate_count: world.crates().len() as u8,
        bullet_count: live.len() as u16,
        mine_count: mine_count as u16,
        tanks,
        bullets,
        crates,
        mines,
    }
}

/// The protocol action for a kernel input.
pub fn input_action(i: &Input) -> Action {
    Action {
        r#move: i.mv,
        turn: i.turn,
        fire: i.fire as u8,
        special: 0,
        _pad0: 0,
    }
}

/// True while the round is in a phase where decisions matter.
pub fn in_play(world: &World) -> bool {
    !matches!(world.phase(), Phase::Countdown | Phase::Over)
}
