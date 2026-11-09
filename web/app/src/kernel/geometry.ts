// Geometry helpers shared by the renderers and overlays. Units: kernel units (1 cell =
// P.cell); angles in 1/65536 turns, 0 along +x, positive toward +y (screen down).
import type { Params, Snapshot } from './wasm';

export const bit = (row: number, c: number) => (row >>> c) & 1;

/** Is cell (c, r) part of the arena? */
export const isActive = (s: Snapshot, c: number, r: number) =>
  r >= 0 && r < s.rows && c >= 0 && c < s.cols && bit(s.active[r], c) === 1;

export interface Wall {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
  horizontal: boolean;
  c: number;
  r: number;
}

/** Wall segments along cell edges (the kernel's boxes extend each by half the thickness). */
export function walls(s: Snapshot, P: Params): Wall[] {
  const out: Wall[] = [];
  for (let r = 0; r <= s.rows; r++) {
    for (let c = 0; c < s.cols; c++) {
      if (bit(s.hwall[r], c)) out.push({ x0: c * P.cell, y0: r * P.cell, x1: (c + 1) * P.cell, y1: r * P.cell, horizontal: true, c, r });
    }
  }
  for (let r = 0; r < s.rows; r++) {
    for (let c = 0; c <= s.cols; c++) {
      if (bit(s.vwall[r], c)) out.push({ x0: c * P.cell, y0: r * P.cell, x1: c * P.cell, y1: (r + 1) * P.cell, horizontal: false, c, r });
    }
  }
  return out;
}

export const angleRad = (a: number) => (a / 65536) * 2 * Math.PI;
const lerp = (a: number, b: number, t: number) => a + (b - a) * t;

/** Shortest-arc interpolation of two kernel angles, in radians. */
export function lerpAngle(a: number, b: number, t: number): number {
  let d = (((b - a) % 65536) + 65536) % 65536;
  if (d > 32768) d -= 65536;
  return angleRad(a + d * t);
}

/** What a renderer gets every animation frame. */
export interface View {
  prev: Snapshot;
  cur: Snapshot;
  /** 0..1, how far the display is between prev and cur. */
  alpha: number;
  P: Params;
  match: MatchInfo;
  banner: Banner | null;
  paused: boolean;
  now: number;
  /** Laser sights: for each tank holding a laser, where a shot fired now would go (corners
   * of the path, kernel units). Everyone sees them (R-WPN-007). */
  sights?: { seat: number; pts: number[] }[];
  /** Spectators (replays) also see hidden mines, faintly. */
  spectator?: boolean;
}

export interface MatchInfo {
  mode: string;
  players: number;
  /** Short labels per seat for scoreboards: 玩家 1, 内置 bot, ... */
  names: string[];
  round: number;
  totals: number[];
}

export type Banner =
  | { kind: 'countdown'; seconds: number }
  | { kind: 'result'; winner: number; text: string };

export type GameEvent =
  | { type: 'fire'; seat: number; x: number; y: number; angle: number }
  | { type: 'bounce'; owner: number; x: number; y: number }
  | { type: 'destroy'; seat: number; x: number; y: number; angle: number; by: number; bounced: boolean }
  | { type: 'respawn'; seat: number; x: number; y: number }
  | { type: 'pickup'; seat: number; weapon: number; x: number; y: number }
  | { type: 'blocked'; seat: number; x: number; y: number }
  | { type: 'explode'; x: number; y: number }
  | { type: 'roundStart'; round: number; switched?: boolean }
  | { type: 'roundEnd'; round: number; winner: number; text: string };

export interface DrawnTank {
  x: number;
  y: number;
  rad: number;
  alive: boolean;
}

/** Tank i drawn between ticks. A tank that just (re)appeared or died is not interpolated. */
export function tankAt(view: View, i: number): DrawnTank {
  const b = view.cur.tanks[i];
  const a = view.prev && view.prev.tanks[i];
  if (!a || !a.alive || !b.alive) return { x: b.x, y: b.y, rad: angleRad(b.angle), alive: b.alive };
  return { x: lerp(a.x, b.x, view.alpha), y: lerp(a.y, b.y, view.alpha), rad: lerpAngle(a.angle, b.angle, view.alpha), alive: true };
}

export interface DrawnBullet {
  id: number;
  x: number;
  y: number;
  owner: number;
  armed: boolean;
  life: number;
  kind: number;
  /** Direction of travel, radians. */
  rad: number;
}

/** Bullets drawn between ticks, matched by id. A bullet that reflected inside the tick is
 * drawn where it is now: straight-line blending would cut the corner. */
export function bulletsAt(view: View): DrawnBullet[] {
  const before = new Map(view.prev ? view.prev.bullets.map((b) => [b.id, b] as const) : []);
  return view.cur.bullets.map((b) => {
    const a = before.get(b.id);
    const straight = a && Math.sign(a.vx) === Math.sign(b.vx) && Math.sign(a.vy) === Math.sign(b.vy);
    const rest = { id: b.id, owner: b.owner, armed: b.armed, life: b.life, kind: b.kind, rad: Math.atan2(b.vy, b.vx) };
    return straight ? { ...rest, x: lerp(a.x, b.x, view.alpha), y: lerp(a.y, b.y, view.alpha) } : { ...rest, x: b.x, y: b.y };
  });
}

/** Running score per seat: past rounds plus the round in play (totals already include it
 * once the result shows). */
export function scores(view: View): number[] {
  const done = view.banner && view.banner.kind === 'result';
  return view.match.totals.slice(0, view.match.players).map((t, i) => t + (done ? 0 : (view.cur.tanks[i]?.score ?? 0)));
}

/** The board's placement on a canvas: kernel units -> device pixels. */
export interface Layout {
  S: number;
  ox: number;
  oy: number;
  dpr: number;
  W: number;
  H: number;
}
