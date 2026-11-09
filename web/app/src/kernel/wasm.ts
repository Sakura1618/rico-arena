// The kernel's browser binding (crates/arena-wasm). Each Kernel is its own module instance
// with one play world and one replay; the snapshot layout is documented in that crate.
import wasmUrl from '../generated/arena.wasm?url';
import { loadBytes } from './bytes';

export interface Exports {
  memory: WebAssembly.Memory;
  arena_in(len: number): number;
  arena_out(): number;
  arena_out_len(): number;
  arena_kernel_version(): number;
  arena_rules_hash(): bigint;
  arena_api_version(): number;
  arena_param(id: number): number;
  arena_round_seed(seed: bigint, round: number): bigint;
  arena_labels(): void;
  /** flags: 1 symmetric map, 2 crates and weapons. */
  arena_new(mode: number, players: number, flags: number, seed: bigint): number;
  /** fire: pressed this tick; hold: the key is down (R-FIRE-001). */
  arena_input(seat: number, mv: number, turn: number, fire: number, hold: number): void;
  arena_step(): void;
  arena_hash(): bigint;
  arena_snapshot(): number;
  arena_replay_bytes(forfeit: number): number;
  arena_bot(seat: number): void;
  arena_policy_load(): number;
  arena_policy_meta(index: number): number;
  arena_policy_bot(seat: number, index: number): void;
  arena_decides_now(): number;
  arena_msg_start(seat: number, decideUs: number, startUs: number): number;
  arena_msg_state(seat: number, skipped: number): number;
  arena_action(seat: number): number;
  arena_replay_load(): number;
  arena_replay_meta(): number;
  arena_replay_verify(): number;
  arena_replay_seek(tick: number): void;
  arena_replay_step(): number;
  arena_replay_snapshot(): number;
  arena_replay_inputs(): number;
  arena_replay_scan(): number;
  arena_los(src: number, a: number, b: number): number;
  arena_aim(src: number, seat: number, maxTicks: number): number;
  /** Test support: crates next to the tanks; the round's replay will not verify. */
  arena_debug_crates(salt: number): number;
}

/** Kernel constants in kernel units (1 cell = P.cell), read once from the module. */
export interface Params {
  halfLength: number;
  halfWidth: number;
  reach: number;
  barrelHalf: number;
  bulletR: number;
  wall: number;
  cell: number;
  countdown: number;
  endDelay: number;
  roundTimeout: number;
  bulletLife: number;
  levels: number;
  crateR: number;
  shieldR: number;
  mineR: number;
  shieldTicks: number;
  pelletR: number;
  gatlingR: number;
  laserR: number;
  missileR: number;
  fragmentR: number;
  twinOffset: number;
  mineVisible: number;
  laserLife: number;
  laserSpeed: number;
}

export interface Tank {
  x: number;
  y: number;
  angle: number;
  alive: boolean;
  side: number;
  respawn: number;
  score: number;
  /** Stored weapons in pickup order (0 empty); the first is in use (R-WPN-001). */
  held: number[];
  /** Uses left of each stored weapon. */
  ammo: number[];
  shield: number;
  freeze: number;
  cooldown: number;
  gun: number;
}

/** A crate at the center of a cell (R-CRATE-003). */
export interface Crate {
  col: number;
  row: number;
  weapon: number;
}

export interface Mine {
  id: number;
  x: number;
  y: number;
  owner: number;
  state: number;
  /** On screen: not yet faded, or stepped on (R-WPN-009). */
  visible: boolean;
}

export interface Bullet {
  id: number;
  x: number;
  y: number;
  vx: number;
  vy: number;
  life: number;
  owner: number;
  armed: boolean;
  /** Projectile kind (R-WPN-003): 0 bullet, 1 twin, 2 pellet, 3 gatling, 4 laser,
   * 5 missile, 6 mine fragment. */
  kind: number;
  /** Missiles: heading in angle units. */
  heading: number;
}

/** One tick of the world as the page sees it. `map` changes whenever a new map is dealt,
 * so a renderer that caches the board redraws it when `map` differs. */
export interface Snapshot {
  map: number;
  tick: number;
  phase: number;
  timer: number;
  playTicks: number;
  overtime: number;
  outcome: number;
  cols: number;
  rows: number;
  players: number;
  nb: number;
  destroyed: number;
  fired: number;
  respawned: number;
  mode: number;
  killers: number;
  /** Crates and weapons are on (R-CRATE-001). */
  weapons: boolean;
  picked: number;
  absorbed: number;
  exploded: number;
  spawned: number;
  crates: Crate[];
  mines: Mine[];
  active: number[];
  hwall: number[];
  vwall: number[];
  tanks: Tank[];
  bullets: Bullet[];
}

export const PHASE = { countdown: 0, playing: 1, endDelay: 2, overtime: 3, over: 4 } as const;
const MAX_BULLETS = 384;
const SNAP = 325 + 8 * MAX_BULLETS;

let compiled: Promise<WebAssembly.Module> | null = null;
function module(): Promise<WebAssembly.Module> {
  compiled ??= loadBytes(wasmUrl).then((b) => WebAssembly.compile(b));
  return compiled;
}

export function readSnapshot(x: Exports, at: number, map: number): Snapshot {
  const v = new Int32Array(x.memory.buffer, at, SNAP);
  const s: Snapshot = {
    map,
    tick: v[0],
    phase: v[1],
    timer: v[2],
    playTicks: v[3],
    overtime: v[4],
    outcome: v[5],
    cols: v[6],
    rows: v[7],
    players: v[8],
    nb: v[9],
    destroyed: v[10],
    fired: v[11],
    respawned: v[12],
    mode: v[13],
    killers: v[15],
    weapons: (v[14] & 2) !== 0,
    picked: v[115] & 0xff,
    absorbed: (v[115] >>> 8) & 0xff,
    exploded: (v[115] >>> 16) & 0xff,
    spawned: (v[115] >>> 24) & 0xff,
    crates: [],
    mines: [],
    active: Array.from(v.subarray(16, 32)),
    hwall: Array.from(v.subarray(32, 49)),
    vwall: Array.from(v.subarray(49, 65)),
    tanks: [],
    bullets: [],
  };
  for (let i = 0; i < s.players; i++) {
    const o = 65 + 8 * i, a = 97 + 4 * i;
    const held = [v[o + 7] & 15, (v[o + 7] >>> 4) & 15, (v[o + 7] >>> 8) & 15];
    const ammo = [v[a] & 255, (v[a] >>> 8) & 255, (v[a] >>> 16) & 255];
    s.tanks.push({
      x: v[o], y: v[o + 1], angle: v[o + 2], alive: v[o + 3] === 1, side: v[o + 4], respawn: v[o + 5], score: v[o + 6],
      held, ammo, shield: v[a + 1], freeze: v[a + 2] & 255, cooldown: (v[a + 2] >>> 8) & 255, gun: v[a + 3] & 0xffff,
    });
  }
  for (let k = 0; k < v[113]; k++) {
    const o = 117 + 4 * k;
    s.crates.push({ col: v[o], row: v[o + 1], weapon: v[o + 2] });
  }
  for (let k = 0; k < v[114]; k++) {
    const o = 133 + 4 * k;
    s.mines.push({ id: v[o], x: v[o + 1], y: v[o + 2], owner: v[o + 3] & 255, state: (v[o + 3] >>> 8) & 255, visible: ((v[o + 3] >>> 16) & 1) === 1 });
  }
  for (let k = 0; k < s.nb; k++) {
    const o = 325 + 8 * k;
    const f = v[o + 6];
    s.bullets.push({
      id: v[o], x: v[o + 1], y: v[o + 2], vx: v[o + 3], vy: v[o + 4], life: v[o + 5],
      owner: f & 255, armed: ((f >>> 8) & 1) === 1, kind: (f >>> 16) & 255, heading: v[o + 7],
    });
  }
  return s;
}

/** Seats whose tank a bullet of `shooter` destroyed this tick, from the packed killers. */
export function killerOf(killers: number, victim: number): number {
  const bits = (killers >>> (4 * victim)) & 0xf;
  for (let k = 0; k < 4; k++) if ((bits >>> k) & 1) return k;
  return -1;
}
export const bounceHit = (killers: number, victim: number) => ((killers >>> (16 + victim)) & 1) === 1;

export class Kernel {
  readonly x: Exports;
  readonly P: Params;

  private constructor(x: Exports) {
    this.x = x;
    const p = (i: number) => x.arena_param(i);
    this.P = Object.freeze({
      halfLength: p(0), halfWidth: p(1), reach: p(2), barrelHalf: p(3), bulletR: p(4), wall: p(5),
      cell: p(6), countdown: p(7), endDelay: p(8), roundTimeout: p(9), bulletLife: p(11), levels: p(12),
      crateR: p(14), shieldR: p(15), mineR: p(16), shieldTicks: p(17), pelletR: p(18), gatlingR: p(19),
      laserR: p(20), missileR: p(21), fragmentR: p(22), twinOffset: p(23), mineVisible: p(24),
      laserLife: p(25), laserSpeed: p(26),
    });
  }

  /** A fresh module instance. */
  static async load(): Promise<Kernel> {
    const inst = await WebAssembly.instantiate(await module(), {});
    return new Kernel(inst.exports as unknown as Exports);
  }

  get versions() {
    return {
      kernel: this.x.arena_kernel_version(),
      rules: (this.x.arena_rules_hash() & 0xffffffffffffffffn).toString(16).padStart(16, '0'),
      api: this.x.arena_api_version(),
    };
  }

  /** Copies bytes into the module's input buffer. */
  put(bytes: Uint8Array | string): void {
    const b = typeof bytes === 'string' ? new TextEncoder().encode(bytes) : bytes;
    const at = this.x.arena_in(b.length);
    new Uint8Array(this.x.memory.buffer, at, b.length).set(b);
  }

  /** A copy of the module's last output. */
  out(len = this.x.arena_out_len()): Uint8Array {
    return new Uint8Array(this.x.memory.buffer, this.x.arena_out(), len).slice();
  }

  outText(len?: number): string {
    return new TextDecoder().decode(this.out(len));
  }

  snapshot(map: number): Snapshot {
    return readSnapshot(this.x, this.x.arena_snapshot(), map);
  }
}
