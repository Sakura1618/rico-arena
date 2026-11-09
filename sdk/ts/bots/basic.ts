// Baseline bot v1, TypeScript edition. Same strategy as sdk/rust/basic-bot:
// 1. dodge the most imminent bullet whose straight path passes within reach;
// 2. with a clear line to the nearest enemy (by path distance), aim, fire with at most two
//    own bullets in flight, and keep a middle distance;
// 3. otherwise drive along the shortest grid path toward it;
// 4. back out for a moment when it made no progress.
// Self-contained: a bot file has no imports at run time; `rico` holds the constants.

interface Tank { x: number; y: number; angle: number; alive: number; side: number }
interface Bullet { x: number; y: number; vx: number; vy: number; owner: number; armed: number }
interface Game { cols: number; rows: number; seat: number; side: number; active: number[]; hwall: number[]; vwall: number[] }
interface View { phase: number; tanks: Tank[]; bullets: Bullet[] }
interface Act { move: number; turn: number; fire: boolean }

const P = rico.params;
const CELL = P.CELL;
const FULL = 1024;
const TURN_PER_DECISION = P.AI_DECISION_TICKS * P.TANK_TURN_RATE;
const ANGLE = P.ANGLE_UNITS;
const DANGER = P.TANK_HALF_LENGTH + P.BULLET_RADIUS + CELL / 20;
const HORIZON = 45;
const FIRE_GAP = 15;
const MAX_IN_FLIGHT = 2;
const NEAR = 1.5 * CELL;
const FAR = 3 * CELL;
const STUCK_WINDOW = 20;
const STUCK_DIST = CELL / 6;
const UNSTICK = 10;
const DIRS: [number, number][] = [[1, 0], [0, 1], [-1, 0], [0, -1]];

let cols = 0;
let rows = 0;
let seat = 0;
let side = 0;
let active: number[] = [];
let hwall: number[] = [];
let vwall: number[] = [];
let fireWait = 0;
let window = 0;
let anchorX = 0;
let anchorY = 0;
let unstick = 0;
let flips = 0;

function start(game: Game): void {
  ({ cols, rows, seat, side, active, hwall, vwall } = game);
}

function cellOn(c: number, r: number): boolean {
  return c >= 0 && r >= 0 && c < cols && r < rows && ((active[r] >>> c) & 1) === 1;
}
function hWall(r: number, c: number): boolean {
  return ((hwall[r] >>> c) & 1) === 1;
}
function vWall(r: number, c: number): boolean {
  return ((vwall[r] >>> c) & 1) === 1;
}
function cellAt(x: number, y: number): [number, number] {
  return [Math.min(cols - 1, Math.max(0, Math.floor(x / CELL))), Math.min(rows - 1, Math.max(0, Math.floor(y / CELL)))];
}

/** Whether a tank can drive from cell (c, r) to its neighbor in direction d. */
function open(c: number, r: number, d: number): boolean {
  if (d === 0) return cellOn(c + 1, r) && !vWall(r, c + 1);
  if (d === 1) return cellOn(c, r + 1) && !hWall(r + 1, c);
  if (d === 2) return cellOn(c - 1, r) && !vWall(r, c);
  return cellOn(c, r - 1) && !hWall(r, c);
}

function bfs(from: [number, number]): number[] {
  const dist: number[] = new Array(cols * rows).fill(255);
  const queue: [number, number][] = [from];
  dist[from[1] * cols + from[0]] = 0;
  for (let h = 0; h < queue.length; h++) {
    const [c, r] = queue[h];
    for (let d = 0; d < 4; d++) {
      const nc = c + DIRS[d][0];
      const nr = r + DIRS[d][1];
      if (open(c, r, d) && dist[nr * cols + nc] === 255) {
        dist[nr * cols + nc] = dist[r * cols + c] + 1;
        queue.push([nc, nr]);
      }
    }
  }
  return dist;
}

/** Approximate straight-line visibility: three parallel rays, a wall check at every cell change.
 * It can miss a wall end that a bullet would clip, so this bot sometimes shoots into a corner
 * and is hit by its own rebound; the Rust SDK has the kernel's exact test (`los::clear`). */
function clear(x0: number, y0: number, x1: number, y1: number, radius: number): boolean {
  const len = Math.hypot(x1 - x0, y1 - y0);
  if (len === 0) return true;
  const nx = (-(y1 - y0) / len) * radius;
  const ny = ((x1 - x0) / len) * radius;
  const steps = Math.ceil(len / (CELL / 16));
  for (let k = -1; k <= 1; k++) {
    let [pc, pr] = cellAt(x0 + k * nx, y0 + k * ny);
    for (let i = 1; i <= steps; i++) {
      const t = i / steps;
      const [c, r] = cellAt(x0 + (x1 - x0) * t + k * nx, y0 + (y1 - y0) * t + k * ny);
      if (c !== pc && r !== pr) {
        // Diagonal step through a corner: both ways around must be open.
        const viaC = !vWall(pr, Math.max(c, pc)) && !hWall(Math.max(r, pr), c);
        const viaR = !hWall(Math.max(r, pr), pc) && !vWall(r, Math.max(c, pc));
        if (!viaC || !viaR) return false;
      } else if (c !== pc) {
        if (vWall(r, Math.max(c, pc))) return false;
      } else if (r !== pr) {
        if (hWall(Math.max(r, pr), c)) return false;
      }
      pc = c;
      pr = r;
    }
  }
  return true;
}

function angleTo(dx: number, dy: number): number {
  return (Math.atan2(dy, dx) / (2 * Math.PI)) * ANGLE;
}
function diff(a: number, b: number): number {
  let d = (a - b) % ANGLE;
  if (d > ANGLE / 2) d -= ANGLE;
  if (d < -ANGLE / 2) d += ANGLE;
  return d;
}
function clamp(v: number): number {
  return Math.max(-FULL, Math.min(FULL, Math.trunc(v)));
}
function turnToward(err: number): number {
  return clamp((err * FULL) / TURN_PER_DECISION);
}
function act(move: number, turn: number, fire = false): Act {
  return { move: clamp(move), turn: clamp(turn), fire };
}

function dodge(me: Tank, bullets: Bullet[]): Act | null {
  let best: number[] | null = null;
  for (const b of bullets) {
    if (b.owner === seat && !b.armed) continue;
    const px = b.x - me.x;
    const py = b.y - me.y;
    const vv = b.vx * b.vx + b.vy * b.vy;
    const pv = px * b.vx + py * b.vy;
    if (vv === 0 || pv >= 0) continue;
    const t = -pv / vv;
    const qx = px + b.vx * t;
    const qy = py + b.vy * t;
    if (t > HORIZON || qx * qx + qy * qy >= DANGER * DANGER) continue;
    if (!clear(b.x, b.y, me.x, me.y, P.BULLET_RADIUS)) continue;
    if (best === null || t < best[0]) best = [t, qx, qy, b.vx, b.vy];
  }
  if (best === null) return null;
  let wx = -best[1];
  let wy = -best[2];
  if (wx * wx + wy * wy < (CELL / 32) ** 2) {
    wx = -best[4];
    wy = best[3];
  }
  const want = angleTo(wx, wy);
  const ahead = diff(want, me.angle);
  const behind = diff(want + ANGLE / 2, me.angle);
  return Math.abs(ahead) <= Math.abs(behind)
    ? act(Math.abs(ahead) < 12000 ? FULL : 0, turnToward(ahead))
    : act(Math.abs(behind) < 12000 ? -FULL : 0, turnToward(behind));
}

/** Records progress; true while backing out of a stuck spot. */
function stuck(me: Tank, wanted: boolean): boolean {
  if (unstick > 0) {
    unstick--;
    return true;
  }
  window++;
  if (window >= STUCK_WINDOW) {
    if (wanted && Math.hypot(me.x - anchorX, me.y - anchorY) < STUCK_DIST) {
      unstick = UNSTICK;
      flips++;
    }
    window = 0;
    anchorX = me.x;
    anchorY = me.y;
  }
  return false;
}

function decide(s: View): Act {
  const me = s.tanks[seat];
  if (!me.alive || s.phase === rico.Phase.COUNTDOWN || s.phase === rico.Phase.OVER) return act(0, 0);
  if (fireWait > 0) fireWait--;
  const evade = dodge(me, s.bullets);
  if (evade !== null) return evade;

  const here = cellAt(me.x, me.y);
  const dist = bfs(here);
  let target = -1;
  let keyPath = Infinity;
  let keyDist = Infinity;
  for (let i = 0; i < s.tanks.length; i++) {
    const t = s.tanks[i];
    if (i === seat || !t.alive || t.side === side) continue;
    const [c, r] = cellAt(t.x, t.y);
    const path = dist[r * cols + c];
    const d2 = (t.x - me.x) ** 2 + (t.y - me.y) ** 2;
    if (path < keyPath || (path === keyPath && d2 < keyDist)) {
      keyPath = path;
      keyDist = d2;
      target = i;
    }
  }
  if (target < 0) {
    stuck(me, false);
    return act(0, 0);
  }
  const t = s.tanks[target];
  if (stuck(me, true)) return act(-FULL, flips % 2 === 0 ? FULL : -FULL);

  if (clear(me.x, me.y, t.x, t.y, P.BULLET_RADIUS)) {
    const err = diff(angleTo(t.x - me.x, t.y - me.y), me.angle);
    const d = Math.max(1, Math.sqrt(keyDist));
    const tolerance = Math.min(3000, Math.max(150, (P.TANK_HALF_WIDTH / d) * (ANGLE / (2 * Math.PI))));
    let own = 0;
    for (const b of s.bullets) if (b.owner === seat) own++;
    const fire = Math.abs(err) <= tolerance && own < MAX_IN_FLIGHT && fireWait === 0;
    if (fire) fireWait = FIRE_GAP;
    return act(d > FAR ? FULL : d < NEAR ? -FULL : 0, turnToward(err), fire);
  }

  const toward = bfs(cellAt(t.x, t.y));
  let gx = t.x;
  let gy = t.y;
  const h = toward[here[1] * cols + here[0]];
  if (h > 0 && h < 255) {
    for (let d = 0; d < 4; d++) {
      const nc = here[0] + DIRS[d][0];
      const nr = here[1] + DIRS[d][1];
      if (open(here[0], here[1], d) && toward[nr * cols + nc] === h - 1) {
        gx = nc * CELL + CELL / 2;
        gy = nr * CELL + CELL / 2;
        break;
      }
    }
  }
  const err = diff(angleTo(gx - me.x, gy - me.y), me.angle);
  return act(Math.abs(err) < 6000 ? FULL : Math.abs(err) < 12000 ? FULL / 2 : 0, turnToward(err));
}
