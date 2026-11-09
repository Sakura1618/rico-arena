// Runs a match in the page: the kernel at a fixed 60 tick/s, seats driven by humans, the
// built-in bot, a trained policy (both in the page's WASM) or a bot on the local server
// (protocol v1 over WebSocket); rounds back to back with the result held on screen. Every
// round's replay (every tick's inputs, format 2) is handed to `onReplay`. Rendering is
// decoupled: `onFrame` gets two snapshots and an interpolation factor every animation frame,
// and display state never feeds back into the kernel.
import { angleRad, type Banner, type GameEvent, type MatchInfo, type View } from './geometry';
import { readHuman, type Human } from './input';
import { bounceHit, Kernel, killerOf, PHASE, type Params, type Snapshot } from './wasm';
import { SHOT, WEAPON } from './weapons';

export const MODES = {
  duel: { code: 0, players: 2, label: '1v1' },
  ffa: { code: 1, players: 4, label: '四人混战' },
  teams: { code: 2, players: 4, label: '团队赛' },
  dm4: { code: 3, players: 4, label: '死斗' },
} as const;
export type ModeName = keyof typeof MODES;

export type SeatSpec =
  | { kind: 'human'; who: Human }
  | { kind: 'builtin' }
  | { kind: 'policy'; name: string; bytes: Uint8Array }
  | { kind: 'server'; bot: string }
  | { kind: 'idle' };

export interface RoundReplay {
  round: number;
  bytes: Uint8Array;
  labels: string[];
  winner: number;
  ticks: number;
  at: number;
}

export interface GameOptions {
  mode: ModeName;
  seats: SeatSpec[];
  seed?: bigint;
  onFrame: (view: View) => void;
  onEvent?: (e: GameEvent) => void;
  onReplay?: (r: RoundReplay) => void;
  onNotice?: (text: string) => void;
  /** WebSocket URL of the server's bot relay (`/api/bot`). */
  botUrl?: string;
  /** Crates and weapons (rulebook v2); on unless switched off. */
  weapons?: boolean;
}

/** Laser sights of the tanks holding a laser (R-WPN-007), from the kernel's aim trace in the
 * play world (`src` 0) or the replay (1). */
export function laserSights(k: Kernel, src: number, s: Snapshot): { seat: number; pts: number[] }[] {
  const out: { seat: number; pts: number[] }[] = [];
  if (!s.weapons || s.phase === PHASE.over) return out;
  s.tanks.forEach((t, seat) => {
    if (!t.alive || t.held[0] !== WEAPON.laser) return;
    const n = k.x.arena_aim(src, seat, k.P.laserLife);
    if (n < 2) return;
    const v = new Int32Array(k.out(n * 8).buffer);
    out.push({ seat, pts: Array.from(v) });
  });
  return out;
}

const STEP = 1000 / 60;
const RESULT_HOLD_MS = 1800;
/** A server bot's reply is awaited this long at a decision tick before the decision is
 * skipped and its previous action holds (league rule: skip, never lose, on a slow reply). */
export const SERVER_REPLY_MS = 100;
/** Nominal budgets announced to server bots, as in the league's provisional season. */
const DECIDE_US = 1000;
const START_US = 100_000;

/** The events between two consecutive snapshots: shots, hits, respawns, bounces. */
export function diffEvents(a: Snapshot, b: Snapshot, P: Params): GameEvent[] {
  const out: GameEvent[] = [];
  for (let i = 0; i < b.players; i++) {
    const t = b.tanks[i];
    if ((b.fired >> i) & 1) {
      const rad = angleRad(t.angle);
      out.push({ type: 'fire', seat: i, x: t.x + Math.cos(rad) * P.reach, y: t.y + Math.sin(rad) * P.reach, angle: t.angle });
    }
    if ((b.destroyed >> i) & 1) {
      const p = a.tanks[i].alive ? a.tanks[i] : t;
      out.push({ type: 'destroy', seat: i, x: p.x, y: p.y, angle: p.angle, by: killerOf(b.killers, i), bounced: bounceHit(b.killers, i) });
    }
    if ((b.respawned >> i) & 1) out.push({ type: 'respawn', seat: i, x: t.x, y: t.y });
    if ((b.picked >> i) & 1) {
      // the crate this tank took: the one gone from the map nearest to it
      const gone = a.crates.filter((c) => !b.crates.some((d) => d.col === c.col && d.row === c.row));
      const at = (c: { col: number; row: number }) => [(c.col + 0.5) * P.cell, (c.row + 0.5) * P.cell];
      let best = gone[0];
      for (const c of gone) {
        const [x, y] = at(c), [bx, by] = at(best);
        if (Math.hypot(x - t.x, y - t.y) < Math.hypot(bx - t.x, by - t.y)) best = c;
      }
      if (best) out.push({ type: 'pickup', seat: i, weapon: best.weapon, x: at(best)[0], y: at(best)[1] });
    }
    if ((b.absorbed >> i) & 1) out.push({ type: 'blocked', seat: i, x: t.x, y: t.y });
  }
  if (b.exploded) {
    for (const m of a.mines) if (!b.mines.some((n) => n.id === m.id)) out.push({ type: 'explode', x: m.x, y: m.y });
  }
  const before = new Map(a.bullets.map((x) => [x.id, x] as const));
  for (const bl of b.bullets) {
    // bullets, twin bullets and the laser: pellets, rounds and fragments would only add noise,
    // and a missile changes direction when it steers
    if (bl.kind !== SHOT.bullet && bl.kind !== SHOT.twin && bl.kind !== SHOT.laser) continue;
    const o = before.get(bl.id);
    if (o && (Math.sign(o.vx) !== Math.sign(bl.vx) || Math.sign(o.vy) !== Math.sign(bl.vy))) {
      out.push({ type: 'bounce', owner: bl.owner, x: bl.x, y: bl.y });
    }
  }
  return out;
}

export function seatLabel(s: SeatSpec): string {
  switch (s.kind) {
    case 'human':
      return s.who === 'p1' ? 'human-1' : 'human-2';
    case 'builtin':
      return 'builtin@2';
    case 'policy':
      return `policy:${s.name}`;
    case 'server':
      return s.bot;
    case 'idle':
      return 'idle';
  }
}

export function seatName(s: SeatSpec): string {
  switch (s.kind) {
    case 'human':
      return s.who === 'p1' ? '玩家 1' : '玩家 2';
    case 'builtin':
      return '内置 bot';
    case 'policy':
      return `策略 ${s.name}`;
    case 'server':
      return s.bot;
    case 'idle':
      return '不动';
  }
}

function randomSeed(): bigint {
  const a = new Uint32Array(2);
  crypto.getRandomValues(a);
  return (BigInt(a[0]) << 32n) | BigInt(a[1]);
}

/** A bot on the local server for one round: frames are [u32 seq][protocol message]. */
class ServerSeat {
  ws: WebSocket;
  ready = false;
  failed: string | null = null;
  seq = 0;
  pending: { seq: number; t0: number } | null = null;
  reply: Uint8Array | null = null;
  /** Milliseconds from sending the last state to its reply. */
  rtt = 0;
  skipped = false;
  skips = 0;
  queue: Uint8Array[] = [];

  constructor(url: string, bot: string, seat: number, start: Uint8Array, onFail: (why: string) => void) {
    this.ws = new WebSocket(url);
    this.ws.binaryType = 'arraybuffer';
    this.ws.onopen = () => this.ws.send(JSON.stringify({ bot, seat }));
    this.ws.onmessage = (m) => {
      if (typeof m.data === 'string') {
        const msg = JSON.parse(m.data);
        if (msg.loaded) this.send(start);
        else if (msg.started) {
          this.ready = true;
          for (const q of this.queue) this.ws.send(q);
          this.queue = [];
        } else if (msg.sitOut) this.failed = 'start over budget';
        else if (msg.fault || msg.error) {
          this.failed = msg.fault || msg.error;
          onFail(this.failed!);
        } else if (msg.skip !== undefined && this.pending && msg.skip === this.pending.seq) {
          this.rtt = performance.now() - this.pending.t0;
          this.reply = new Uint8Array(0);
        }
        return;
      }
      const b = new Uint8Array(m.data as ArrayBuffer);
      const seq = new DataView(b.buffer).getUint32(0, true);
      if (this.pending && seq === this.pending.seq) {
        this.rtt = performance.now() - this.pending.t0;
        this.reply = b.subarray(4);
      }
    };
    this.ws.onerror = () => {
      // closing a socket that is still connecting fires an error too: not a fault
      if (!this.failed && !this.closing) {
        this.failed = '连不上本地服务';
        onFail(this.failed);
      }
    };
    this.ws.onclose = () => {
      if (!this.failed && !this.closing) this.failed = 'connection closed';
    };
  }
  closing = false;

  private send(msg: Uint8Array): number {
    const seq = ++this.seq;
    const b = new Uint8Array(4 + msg.length);
    new DataView(b.buffer).setUint32(0, seq, true);
    b.set(msg, 4);
    if (this.ws.readyState === WebSocket.OPEN && (this.ready || this.seq === 1)) this.ws.send(b);
    else this.queue.push(b);
    return seq;
  }

  request(state: Uint8Array): void {
    this.reply = null;
    this.pending = { seq: this.send(state), t0: performance.now() };
  }

  close(): void {
    this.closing = true;
    try {
      this.ws.close();
    } catch {
      /* already closed */
    }
  }
}

export class Game {
  readonly k: Kernel;
  readonly match: MatchInfo & { modeName: ModeName; seed: bigint; seats: SeatSpec[] };
  private o: GameOptions;
  private prev: Snapshot | null = null;
  private cur: Snapshot;
  private hold: { until: number; winner: number; text: string } | null = null;
  private pausedFlag = false;
  private pausedAt = 0;
  private acc = 0;
  private last = performance.now();
  private raf = 0;
  private mapSerial = 0;
  private policyIndex = new Map<string, number>();
  private server: (ServerSeat | null)[] = [];
  private forfeit = 0;
  private stopped = false;
  /** The tick whose page-side inputs (humans, built-in bot, policies) are already set:
   * while a server bot's reply is awaited the same tick is tried again, and reading a
   * human again would drop a fire press, running a bot again would advance its state. */
  private fedTick = -1;
  /** Frame intervals (ms) of the last 600 animation frames, for the frame-rate check. */
  readonly frameTimes: number[] = [];
  /** Server-bot decisions that waited for a reply and how long, for the latency check. */
  readonly waits: number[] = [];
  lastView: View | null = null;

  private constructor(k: Kernel, o: GameOptions) {
    this.k = k;
    this.o = o;
    const m = MODES[o.mode];
    this.match = {
      mode: m.label,
      modeName: o.mode,
      players: m.players,
      names: [],
      round: 0,
      totals: [0, 0, 0, 0],
      seed: o.seed ?? randomSeed(),
      seats: [],
    };
    this.setSeats(o.seats);
    this.cur = this.startRound();
  }

  static async start(o: GameOptions): Promise<Game> {
    const g = new Game(await Kernel.load(), o);
    g.raf = requestAnimationFrame((t) => g.frame(t));
    return g;
  }

  private setSeats(seats: SeatSpec[]) {
    const n = this.match.players;
    this.match.seats = Array.from({ length: n }, (_, i) => seats[i] ?? { kind: 'builtin' });
    this.match.names = this.match.seats.map(seatName);
    for (const s of this.match.seats) {
      if (s.kind === 'policy' && !this.policyIndex.has(s.name)) {
        this.k.put(s.bytes);
        const idx = this.k.x.arena_policy_load();
        if (idx < 0) throw new Error(`策略 ${s.name} 无法加载：${this.k.outText()}`);
        this.policyIndex.set(s.name, idx);
      }
    }
  }

  private startRound(): Snapshot {
    const m = MODES[this.match.modeName];
    const x = this.k.x;
    this.k.put(this.match.seats.map(seatLabel).join('\n'));
    x.arena_labels();
    const seed = x.arena_round_seed(this.match.seed, this.match.round);
    if (x.arena_new(m.code, m.players, this.o.weapons === false ? 0 : 2, seed) !== 0) throw new Error('invalid mode');
    this.mapSerial += 1;
    this.fedTick = -1;
    this.prev = null;
    this.hold = null;
    this.acc = 0;
    this.forfeit = 0;
    for (const s of this.server) s?.close();
    this.server = this.match.seats.map((s, seat) => {
      if (s.kind !== 'server') return null;
      if (!this.o.botUrl) {
        this.o.onNotice?.(`${s.bot} 需要本地服务`);
        return null;
      }
      const len = x.arena_msg_start(seat, DECIDE_US, START_US);
      const start = this.k.out(len);
      return new ServerSeat(this.o.botUrl, s.bot, seat, start, (why) => {
        this.forfeit |= 1 << seat;
        this.o.onNotice?.(`${seat + 1} 号（${s.bot}）判负：${why}`);
      });
    });
    this.cur = this.k.snapshot(this.mapSerial);
    this.o.onEvent?.({ type: 'roundStart', round: this.match.round });
    return this.cur;
  }

  /** Feeds every seat's input for the coming tick. False when a server bot's reply is
   * still awaited (the tick waits). */
  private inputs(): boolean {
    const x = this.k.x;
    const decides = x.arena_decides_now() === 1;
    const fresh = this.cur.tick !== this.fedTick;
    this.fedTick = this.cur.tick;
    let waiting = false;
    this.match.seats.forEach((s, seat) => {
      if (!fresh && s.kind !== 'server') return;
      switch (s.kind) {
        case 'human': {
          const i = readHuman(s.who);
          x.arena_input(seat, i.mv, i.turn, i.fire ? 1 : 0, i.hold ? 1 : 0);
          break;
        }
        case 'builtin':
          x.arena_bot(seat);
          break;
        case 'policy':
          x.arena_policy_bot(seat, this.policyIndex.get(s.name)!);
          break;
        case 'idle':
          x.arena_input(seat, 0, 0, 0, 0);
          break;
        case 'server': {
          const b = this.server[seat];
          if (!b || !decides) break;
          if (b.failed || (this.forfeit >> seat) & 1) {
            x.arena_input(seat, 0, 0, 0, 0);
            break;
          }
          if (!b.ready) {
            b.skips += 1; // still starting: this decision is skipped, the seat holds
            break;
          }
          if (!b.pending) {
            const len = x.arena_msg_state(seat, b.skipped ? 1 : 0);
            b.request(this.k.out(len));
          }
          const p = b.pending!;
          if (b.reply) {
            this.waits.push(b.rtt);
            if (this.waits.length > 2000) this.waits.shift();
            if (b.reply.length > 0) {
              this.k.put(b.reply);
              const r = x.arena_action(seat);
              if (r !== 0) {
                this.forfeit |= 1 << seat;
                b.failed = r === 2 ? 'illegal action' : 'malformed action';
                this.o.onNotice?.(`${seat + 1} 号（${s.bot}）判负：${b.failed}`);
              }
              b.skipped = false;
            } else {
              b.skipped = true;
              b.skips += 1;
            }
            b.pending = null;
            b.reply = null;
          } else if (performance.now() - p.t0 >= SERVER_REPLY_MS) {
            b.skipped = true;
            b.skips += 1;
            b.pending = null;
          } else {
            waiting = true;
          }
          break;
        }
      }
    });
    return !waiting;
  }

  /** On landing on a decision tick, sends the server bots their state at once, so the
   * replies are usually back before the next frame steps this tick. */
  private prefetch(): void {
    const x = this.k.x;
    if (x.arena_decides_now() !== 1) return;
    this.server.forEach((b, seat) => {
      if (!b || !b.ready || b.pending || b.failed || (this.forfeit >> seat) & 1) return;
      b.request(this.k.out(x.arena_msg_state(seat, b.skipped ? 1 : 0)));
    });
  }

  private step(): boolean {
    if (!this.inputs()) return false;
    this.k.x.arena_step();
    this.prefetch();
    this.prev = this.cur;
    this.cur = this.k.snapshot(this.mapSerial);
    this.emit(this.prev, this.cur);
    if (this.cur.phase === PHASE.over) this.finishRound();
    return true;
  }

  private emit(a: Snapshot, b: Snapshot) {
    const ev = this.o.onEvent;
    if (ev) for (const e of diffEvents(a, b, this.k.P)) ev(e);
  }

  private finishRound() {
    const cur = this.cur;
    cur.tanks.forEach((t, i) => {
      this.match.totals[i] += t.score;
    });
    let text = '平局';
    let winner = -1;
    if (cur.outcome >= 0) {
      winner = cur.outcome;
      text = cur.mode === 2 ? `${winner === 0 ? '甲' : '乙'}队获胜` : `${winner + 1} 号获胜`;
    }
    this.hold = { until: performance.now() + RESULT_HOLD_MS, winner, text };
    const len = this.k.x.arena_replay_bytes(this.forfeit);
    if (len > 0) {
      this.o.onReplay?.({
        round: this.match.round,
        bytes: this.k.out(len),
        labels: this.match.seats.map(seatLabel),
        winner,
        ticks: cur.tick,
        at: Date.now(),
      });
    }
    for (const s of this.server) s?.close();
    this.o.onEvent?.({ type: 'roundEnd', round: this.match.round, winner, text });
  }

  private banner(): Banner | null {
    if (this.hold) return { kind: 'result', winner: this.hold.winner, text: this.hold.text };
    if (this.cur.phase === PHASE.countdown) return { kind: 'countdown', seconds: Math.ceil(this.cur.timer / 60) };
    return null;
  }

  private frame(now: number) {
    if (this.stopped) return;
    const dt = Math.min(100, now - this.last);
    this.frameTimes.push(now - this.last);
    if (this.frameTimes.length > 600) this.frameTimes.shift();
    this.last = now;
    if (this.hold && !this.pausedFlag && now >= this.hold.until) {
      this.match.round += 1;
      this.startRound();
    }
    if (!this.pausedFlag && !this.hold) {
      this.acc += dt;
      while (this.acc >= STEP) {
        if (!this.step()) {
          // waiting on a server bot: keep at most one tick of backlog
          this.acc = Math.min(this.acc, STEP);
          break;
        }
        this.acc -= STEP;
        if (this.hold) {
          this.acc = 0;
          break;
        }
      }
    }
    const alpha = this.pausedFlag || this.hold || !this.prev ? 1 : Math.min(1, this.acc / STEP);
    const view: View = {
      prev: this.prev || this.cur,
      cur: this.cur,
      alpha,
      P: this.k.P,
      // a copy: the HUD may hold a view while restart() changes the match
      match: { ...this.match, names: [...this.match.names], totals: [...this.match.totals] },
      banner: this.banner(),
      paused: this.pausedFlag,
      now,
      sights: laserSights(this.k, 0, this.cur),
    };
    this.lastView = view;
    try {
      this.o.onFrame(view);
    } catch (err) {
      console.error(err);
    }
    this.raf = requestAnimationFrame((t) => this.frame(t));
  }

  /** A new match: new seed, scores reset. `weapons` switches crates on or off. */
  restart(mode?: ModeName, seats?: SeatSpec[], weapons?: boolean): void {
    if (weapons !== undefined) this.o.weapons = weapons;
    if (mode) {
      const m = MODES[mode];
      this.match.modeName = mode;
      this.match.mode = m.label;
      this.match.players = m.players;
    }
    if (seats) this.setSeats(seats);
    this.match.seed = randomSeed();
    this.match.round = 0;
    this.match.totals = [0, 0, 0, 0];
    this.startRound();
  }

  pause(on = !this.pausedFlag): boolean {
    if (on && !this.pausedFlag) this.pausedAt = performance.now();
    if (!on && this.pausedFlag && this.hold) this.hold.until += performance.now() - this.pausedAt;
    this.pausedFlag = on;
    return on;
  }

  get paused(): boolean {
    return this.pausedFlag;
  }

  /** Skipped server-bot decisions per seat this round. */
  get serverSkips(): number[] {
    return this.server.map((s) => (s ? s.skips : 0));
  }

  stop(): void {
    this.stopped = true;
    cancelAnimationFrame(this.raf);
    for (const s of this.server) s?.close();
  }
}
