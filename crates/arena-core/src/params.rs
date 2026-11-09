//! Kernel parameters, copied from the `kernel` fields of `docs/rulebook/params-v2.json`.
//!
//! Every constant tagged with a trailing `// <id>` comment is compared with the parameter
//! table by `scripts/check-rulebook.mjs`. Untagged constants are derived from tagged ones.

// ---- units (R-UNIT-001, R-UNIT-002, R-UNIT-003) ----
pub const CELL: i32 = 1_048_576; // units.cell_units
pub const TICK_HZ: i32 = 60; // units.tick_hz
pub const ANGLE_UNITS: i32 = 65_536; // units.angle_units
pub const AI_DECISION_TICKS: i32 = 2; // units.ai_decision_ticks
pub const INPUT_LEVELS: i32 = 1024; // input.levels

// ---- map (R-MAP-001 .. R-MAP-005) ----
pub const WALL_THICKNESS: i32 = 83_886; // map.wall_thickness
pub const COLS_DUEL: [i32; 2] = [6, 8]; // map.cols_duel
pub const ROWS_DUEL: [i32; 2] = [4, 5]; // map.rows_duel
pub const COLS_MULTI: [i32; 2] = [9, 11]; // map.cols_multi
pub const ROWS_MULTI: [i32; 2] = [6, 7]; // map.rows_multi
pub const HOLES_MAX: i32 = 3; // map.holes_max
pub const OPEN_RATE: i32 = 307; // map.open_rate

// ---- tank (R-TANK-001 .. R-TANK-012) ----
pub const HALF_LENGTH: i32 = 212_861; // tank.half_length
pub const HALF_WIDTH: i32 = 159_384; // tank.half_width
pub const BARREL_REACH: i32 = 285_213; // tank.barrel_reach
pub const BARREL_HALF_WIDTH: i32 = 41_943; // tank.barrel_half_width
pub const FORWARD_SPEED: i32 = 27_962; // tank.forward_speed
pub const REVERSE_SPEED: i32 = 22_370; // tank.reverse_speed
pub const TURN_RATE: i32 = 869; // tank.turn_rate
pub const ROT_PUSH_CAP: i32 = 36_700; // tank.rot_push_cap
pub const SEP_CAP: i32 = 27_962; // tank.sep_cap
pub const SEP_PASSES: i32 = 3; // tank.sep_passes

// ---- bullet (R-FIRE-003, R-FIRE-004, R-FIRE-006, R-BULLET-001, R-BULLET-002) ----
pub const BULLET_SPEED: i32 = 31_457; // bullet.speed
pub const BULLET_RADIUS: i32 = 41_943; // bullet.radius
pub const BULLET_LIFETIME: i32 = 600; // bullet.lifetime
pub const BULLET_MAX_ALIVE: i32 = 5; // bullet.max_alive
pub const MUZZLE_DISTANCE: i32 = 274_727; // bullet.muzzle_distance
pub const ARM_CLEARANCE: i32 = 136_315; // bullet.arm_clearance

// ---- round and modes (R-ROUND-*, R-MODE-*) ----
pub const COUNTDOWN: i32 = 156; // round.countdown
pub const END_DELAY: i32 = 240; // round.end_delay
pub const ROUND_TIMEOUT: i32 = 3600; // round.timeout
pub const SURVIVOR_POINTS: i32 = 1; // round.survivor_points
pub const DM_DURATION: i32 = 3600; // deathmatch.duration
pub const DM_RESPAWN_DELAY: i32 = 156; // deathmatch.respawn_delay
pub const DM_KILL_POINTS: i32 = 1; // deathmatch.kill_points
pub const DM_SUICIDE_POINTS: i32 = -1; // deathmatch.suicide_points
pub const DM_OVERTIME: i32 = 3600; // deathmatch.overtime
pub const TEAM_SIZE: i32 = 2; // team.size
pub const FFA_PLAYERS: i32 = 4; // ffa.players

// ---- crates (R-CRATE-*) ----
pub const CRATE_INTERVAL: [i32; 2] = [360, 960]; // crate.interval
pub const CRATE_MAX_ALIVE: i32 = 3; // crate.max_alive
pub const CRATE_MAX_PAIRS: i32 = 2; // crate.max_pairs
pub const CRATE_RADIUS: i32 = 178_258; // crate.radius

// ---- weapons (R-WPN-*) ----
pub const WEAPON_HOLD_MAX: i32 = 3; // weapon.hold_max
pub const WEAPON_MAX_PROJECTILES: i32 = 384; // weapon.max_projectiles
pub const WEAPON_MAX_MINES: i32 = 48; // weapon.max_mines
pub const TWIN_BULLETS: i32 = 10; // twin.bullets
pub const TWIN_OFFSET: i32 = 47_186; // twin.offset
pub const TWIN_LIFETIME: i32 = 360; // twin.lifetime
pub const SHOTGUN_SHOTS: i32 = 3; // shotgun.shots
pub const SHOTGUN_PELLETS: i32 = 20; // shotgun.pellets
pub const SHOTGUN_SPACING: i32 = 146; // shotgun.spacing
pub const SHOTGUN_SPEED: [i32; 2] = [52_429, 61_167]; // shotgun.speed
pub const SHOTGUN_RADIUS: i32 = 26_214; // shotgun.radius
pub const SHOTGUN_LIFETIME: i32 = 126; // shotgun.lifetime
pub const SHOTGUN_COOLDOWN: i32 = 66; // shotgun.cooldown
pub const GATLING_ROUNDS: i32 = 20; // gatling.rounds
pub const GATLING_SPINUP: i32 = 12; // gatling.spinup
pub const GATLING_INTERVAL: [i32; 2] = [5, 6]; // gatling.interval
pub const GATLING_SPEED: i32 = 48_934; // gatling.speed
pub const GATLING_RADIUS: i32 = 23_069; // gatling.radius
pub const GATLING_LIFETIME: i32 = 120; // gatling.lifetime
pub const LASER_SPEED: i32 = 314_573; // laser.speed
pub const LASER_RADIUS: i32 = 20_972; // laser.radius
pub const LASER_LIFETIME: i32 = 60; // laser.lifetime
pub const LASER_FREEZE: i32 = 18; // laser.freeze
pub const MISSILE_SPEED: i32 = 30_583; // missile.speed
pub const MISSILE_RADIUS: i32 = 73_400; // missile.radius
pub const MISSILE_LIFETIME: i32 = 600; // missile.lifetime
pub const MISSILE_STRAIGHT: i32 = 120; // missile.straight
pub const MISSILE_TURN_RATE: i32 = 546; // missile.turn_rate
pub const MINE_COUNT: i32 = 3; // mine.count
pub const MINE_DROP: i32 = 346_030; // mine.drop
pub const MINE_RADIUS: i32 = 120_586; // mine.radius
pub const MINE_VISIBLE: i32 = 90; // mine.visible
pub const MINE_FRAGMENTS: i32 = 16; // mine.fragments
pub const MINE_FRAGMENT_SPEED: i32 = 52_429; // mine.fragment_speed
pub const MINE_FRAGMENT_RADIUS: i32 = 41_943; // mine.fragment_radius
pub const MINE_FRAGMENT_LIFETIME: i32 = 30; // mine.fragment_lifetime
pub const SHIELD_DURATION: i32 = 360; // shield.duration
pub const SHIELD_RADIUS: i32 = 440_402; // shield.radius

/// Every tagged parameter in declaration order; ranges contribute both ends. Feeds the
/// rules hash (R-TICK-004).
pub const RULE_PARAMS: [i64; 91] = [
    CELL as i64,
    TICK_HZ as i64,
    ANGLE_UNITS as i64,
    AI_DECISION_TICKS as i64,
    INPUT_LEVELS as i64,
    WALL_THICKNESS as i64,
    COLS_DUEL[0] as i64,
    COLS_DUEL[1] as i64,
    ROWS_DUEL[0] as i64,
    ROWS_DUEL[1] as i64,
    COLS_MULTI[0] as i64,
    COLS_MULTI[1] as i64,
    ROWS_MULTI[0] as i64,
    ROWS_MULTI[1] as i64,
    HOLES_MAX as i64,
    OPEN_RATE as i64,
    HALF_LENGTH as i64,
    HALF_WIDTH as i64,
    BARREL_REACH as i64,
    BARREL_HALF_WIDTH as i64,
    FORWARD_SPEED as i64,
    REVERSE_SPEED as i64,
    TURN_RATE as i64,
    ROT_PUSH_CAP as i64,
    SEP_CAP as i64,
    SEP_PASSES as i64,
    BULLET_SPEED as i64,
    BULLET_RADIUS as i64,
    BULLET_LIFETIME as i64,
    BULLET_MAX_ALIVE as i64,
    MUZZLE_DISTANCE as i64,
    ARM_CLEARANCE as i64,
    COUNTDOWN as i64,
    END_DELAY as i64,
    ROUND_TIMEOUT as i64,
    SURVIVOR_POINTS as i64,
    DM_DURATION as i64,
    DM_RESPAWN_DELAY as i64,
    DM_KILL_POINTS as i64,
    DM_SUICIDE_POINTS as i64,
    DM_OVERTIME as i64,
    TEAM_SIZE as i64,
    FFA_PLAYERS as i64,
    CRATE_INTERVAL[0] as i64,
    CRATE_INTERVAL[1] as i64,
    CRATE_MAX_ALIVE as i64,
    CRATE_MAX_PAIRS as i64,
    CRATE_RADIUS as i64,
    WEAPON_HOLD_MAX as i64,
    WEAPON_MAX_PROJECTILES as i64,
    WEAPON_MAX_MINES as i64,
    TWIN_BULLETS as i64,
    TWIN_OFFSET as i64,
    TWIN_LIFETIME as i64,
    SHOTGUN_SHOTS as i64,
    SHOTGUN_PELLETS as i64,
    SHOTGUN_SPACING as i64,
    SHOTGUN_SPEED[0] as i64,
    SHOTGUN_SPEED[1] as i64,
    SHOTGUN_RADIUS as i64,
    SHOTGUN_LIFETIME as i64,
    SHOTGUN_COOLDOWN as i64,
    GATLING_ROUNDS as i64,
    GATLING_SPINUP as i64,
    GATLING_INTERVAL[0] as i64,
    GATLING_INTERVAL[1] as i64,
    GATLING_SPEED as i64,
    GATLING_RADIUS as i64,
    GATLING_LIFETIME as i64,
    LASER_SPEED as i64,
    LASER_RADIUS as i64,
    LASER_LIFETIME as i64,
    LASER_FREEZE as i64,
    MISSILE_SPEED as i64,
    MISSILE_RADIUS as i64,
    MISSILE_LIFETIME as i64,
    MISSILE_STRAIGHT as i64,
    MISSILE_TURN_RATE as i64,
    MINE_COUNT as i64,
    MINE_DROP as i64,
    MINE_RADIUS as i64,
    MINE_VISIBLE as i64,
    MINE_FRAGMENTS as i64,
    MINE_FRAGMENT_SPEED as i64,
    MINE_FRAGMENT_RADIUS as i64,
    MINE_FRAGMENT_LIFETIME as i64,
    SHIELD_DURATION as i64,
    SHIELD_RADIUS as i64,
    // Derived geometry is part of the rules too.
    WALL_HALF as i64,
    BARREL_CENTER as i64,
    BARREL_HALF_LENGTH as i64,
];

// ---- derived ----

/// Half the wall thickness; wall segments also extend this far past their end points.
pub const WALL_HALF: i32 = WALL_THICKNESS / 2;
pub const HALF_CELL: i32 = CELL / 2;
/// The barrel rectangle spans local x from `HALF_LENGTH` to `BARREL_REACH`.
pub const BARREL_CENTER: i32 = (HALF_LENGTH + BARREL_REACH) / 2;
pub const BARREL_HALF_LENGTH: i32 = (BARREL_REACH - HALF_LENGTH) / 2;
/// Upper bound on the distance from a tank's center to any point of its shape, rounded up.
pub const TANK_REACH: i32 = 290_000;
/// Upper bound on a tank's center displacement in one tick (R-TANK-012):
/// own motion + rotation push (both axes at the cap) + separation, rounded up.
pub const MAX_TANK_STEP: i32 = 107_826;

const _: () = assert!(WALL_THICKNESS % 2 == 0);
const _: () = assert!((HALF_LENGTH + BARREL_REACH) % 2 == 0);
const _: () = assert!(BARREL_CENTER - BARREL_HALF_LENGTH == HALF_LENGTH);
const _: () = assert!(BARREL_CENTER + BARREL_HALF_LENGTH == BARREL_REACH);
// sqrt(272861^2 + 41943^2) and sqrt(212861^2 + 159384^2) are both below TANK_REACH.
const _: () = assert!(
    (BARREL_REACH as i64) * (BARREL_REACH as i64)
        + (BARREL_HALF_WIDTH as i64) * (BARREL_HALF_WIDTH as i64)
        < (TANK_REACH as i64) * (TANK_REACH as i64)
);
// 27962 + 36700 * sqrt(2) + 27962 = 107825.9...
const _: () = {
    let rot = ROT_PUSH_CAP as i64;
    let rest = (MAX_TANK_STEP - FORWARD_SPEED - SEP_CAP) as i64;
    assert!(rest * rest >= 2 * rot * rot);
    assert!((rest - 1) * (rest - 1) < 2 * rot * rot);
};

// A tank cannot catch its own bullet the tick after protection ends (R-FIRE-006): the
// clearance covers the largest center step plus the farthest shape point's sweep while
// turning (TANK_REACH * TURN_RATE * 2 pi / ANGLE_UNITS, bounded above with pi < 22 / 7).
const _: () = assert!(
    (ARM_CLEARANCE as i64) * 7 * ANGLE_UNITS as i64
        >= (MAX_TANK_STEP as i64) * 7 * ANGLE_UNITS as i64
            + TANK_REACH as i64 * TURN_RATE as i64 * 44
);
