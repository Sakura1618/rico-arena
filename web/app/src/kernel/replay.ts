// A replay in the page: loads it into its own kernel instance, scans it once for the
// timeline (shots, hits) and the bullet paths, then plays and seeks. Seeking goes through
// the kernel's keyframes (every 120 ticks), so any tick is at most 119 steps away.
import { diffEvents, laserSights } from './game';
import type { GameEvent, MatchInfo, View } from './geometry';
import type { BulletPath, HitMark } from '../render/overlay';
import { bounceHit, Kernel, killerOf, PHASE, readSnapshot, type Snapshot } from './wasm';

export interface ReplayMeta {
  format: number;
  kernel: number;
  rules: string;
  api: number;
  mode: number;
  players: number;
  symmetric: boolean;
  /** Crates and weapons were on. */
  weapons: boolean;
  seed: string;
  seats: string[];
  end: number;
  recordedEnd: number;
  outcome: number;
  forfeit: number;
}

export interface TimelineMark {
  tick: number;
  seat: number;
  kind: 'fire' | 'kill';
}

const MODE_LABEL = ['1v1', '四人混战', '团队赛', '死斗'];
const REPLAY_MAP = 1_000_000; // map serials of replays, apart from live games

export class ReplayPlayer {
  readonly k: Kernel;
  meta!: ReplayMeta;
  paths: BulletPath[] = [];
  hits: HitMark[] = [];
  marks: TimelineMark[] = [];
  private serial = REPLAY_MAP;
  private prev: Snapshot | null = null;
  cur!: Snapshot;
  /** Fractional playback position, ticks. */
  pos = 0;
  /** Milliseconds the last seek took (re-simulation and snapshot). */
  lastSeekMs = 0;

  private constructor(k: Kernel) {
    this.k = k;
  }

  static async create(): Promise<ReplayPlayer> {
    return new ReplayPlayer(await Kernel.load());
  }

  load(bytes: Uint8Array): void {
    const x = this.k.x;
    this.k.put(bytes);
    if (x.arena_replay_load() !== 0) throw new Error(this.k.outText());
    this.serial += 1;
    this.meta = JSON.parse(this.k.outText(x.arena_replay_meta()));
    this.scan();
    x.arena_replay_seek(0);
    this.prev = null;
    this.cur = this.snap();
    this.pos = 0;
  }

  private snap(): Snapshot {
    return readSnapshot(this.k.x, this.k.x.arena_replay_snapshot(), this.serial);
  }

  /** One pass over the game: timeline marks, bullet paths, hits. */
  private scan(): void {
    const x = this.k.x;
    const len = x.arena_replay_scan();
    const v = new Int32Array(this.k.out(len).buffer);
    const paths = new Map<number, BulletPath>();
    const marks: TimelineMark[] = [];
    const kills: { tick: number; seat: number; by: number; bounced: boolean }[] = [];
    let at = 0;
    while (at < v.length) {
      const [tick, fired, destroyed, , killers, nb] = v.subarray(at, at + 6);
      at += 6;
      for (let s = 0; s < 4; s++) {
        if ((fired >> s) & 1) marks.push({ tick, seat: s, kind: 'fire' });
        if ((destroyed >> s) & 1) {
          marks.push({ tick, seat: s, kind: 'kill' });
          kills.push({ tick, seat: s, by: killerOf(killers, s), bounced: bounceHit(killers, s) });
        }
      }
      for (let k = 0; k < nb; k++) {
        const id = v[at], bx = v[at + 1], by = v[at + 2];
        at += 3;
        let p = paths.get(id);
        if (!p) {
          // the scan does not carry owners: they are read from the snapshots below
          p = { id, owner: 0, ticks: [], xs: [], ys: [] };
          paths.set(id, p);
        }
        p.ticks.push(tick);
        p.xs.push(bx);
        p.ys.push(by);
      }
    }
    this.paths = [...paths.values()];
    this.marks = marks;
    // positions and owners come from the snapshots at those ticks
    this.hits = kills.map((h) => {
      x.arena_replay_seek(h.tick);
      const s = this.snap();
      return { ...h, x: s.tanks[h.seat].x, y: s.tanks[h.seat].y };
    });
    const byFirstTick = new Map<number, BulletPath[]>();
    for (const p of this.paths) {
      const t = p.ticks[0];
      if (!byFirstTick.has(t)) byFirstTick.set(t, []);
      byFirstTick.get(t)!.push(p);
    }
    for (const [t, ps] of byFirstTick) {
      x.arena_replay_seek(t);
      const s = this.snap();
      for (const p of ps) p.owner = s.bullets.find((b) => b.id === p.id)?.owner ?? 0;
    }
  }

  get end(): number {
    return this.meta.end;
  }

  get tick(): number {
    return this.cur.tick;
  }

  /** Jumps to a tick. */
  seek(tick: number): GameEvent[] {
    const t0 = performance.now();
    const t = Math.max(0, Math.min(this.end, Math.round(tick)));
    const x = this.k.x;
    if (t === this.cur.tick + 1) return this.advance();
    x.arena_replay_seek(Math.max(0, t - 1));
    this.prev = t > 0 ? this.snap() : null;
    if (t > 0) x.arena_replay_step();
    this.cur = this.snap();
    this.pos = t;
    this.lastSeekMs = performance.now() - t0;
    return [{ type: 'roundStart', round: 0, switched: true }];
  }

  /** Plays one tick forward; the events it produced. */
  advance(): GameEvent[] {
    if (this.cur.tick >= this.end) return [];
    const x = this.k.x;
    if (x.arena_replay_step() === 0) return [];
    this.prev = this.cur;
    this.cur = this.snap();
    this.pos = this.cur.tick;
    return diffEvents(this.prev, this.cur, this.k.P);
  }

  /** The inputs of the step that led here: move, turn, fire per seat. */
  inputs(): { mv: number; turn: number; fire: boolean }[] {
    const v = new Int32Array(this.k.x.memory.buffer, this.k.x.arena_replay_inputs(), 12);
    return Array.from({ length: this.meta.players }, (_, s) => ({ mv: v[3 * s], turn: v[3 * s + 1], fire: v[3 * s + 2] === 1 }));
  }

  /** Pairs of living tanks with a clear line between them. */
  sight(): [number, number][] {
    const out: [number, number][] = [];
    const t = this.cur.tanks;
    for (let a = 0; a < t.length; a++)
      for (let b = a + 1; b < t.length; b++) if (t[a].alive && t[b].alive && this.k.x.arena_los(1, a, b) === 1) out.push([a, b]);
    return out;
  }

  /** Where a shot from each seat would go now. */
  aims(): ([number, number][] | null)[] {
    return this.cur.tanks.map((t, s) => {
      if (!t.alive) return null;
      // four seconds of flight and four bounces at most: enough to read the aim
      const n = this.k.x.arena_aim(1, s, 240);
      if (n === 0) return null;
      const v = new Int32Array(this.k.out(n * 8).buffer);
      return Array.from({ length: Math.min(n, 6) }, (_, i) => [v[2 * i], v[2 * i + 1]] as [number, number]);
    });
  }

  verify(): string | null {
    return this.k.x.arena_replay_verify() === 0 ? null : this.k.outText();
  }

  view(alpha: number, now: number, paused: boolean): View {
    const m = this.meta;
    const match: MatchInfo = {
      mode: MODE_LABEL[m.mode] ?? '',
      players: m.players,
      names: m.seats,
      round: 0,
      totals: [0, 0, 0, 0],
    };
    const atEnd = this.cur.tick >= this.end;
    const banner =
      this.cur.phase === PHASE.countdown
        ? { kind: 'countdown' as const, seconds: Math.ceil(this.cur.timer / 60) }
        : atEnd && m.outcome !== -2
          ? { kind: 'result' as const, winner: m.outcome, text: m.outcome >= 0 ? (m.mode === 2 ? `${m.outcome === 0 ? '甲' : '乙'}队获胜` : `${m.outcome + 1} 号获胜`) : '平局' }
          : null;
    return {
      prev: this.prev ?? this.cur,
      cur: this.cur,
      alpha,
      P: this.k.P,
      match,
      banner,
      paused,
      now,
      sights: laserSights(this.k, 1, this.cur),
      spectator: true,
    };
  }
}
