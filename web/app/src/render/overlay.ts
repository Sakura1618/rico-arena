// Annotations drawn over any theme's board, on a canvas of their own: bullet paths and hit
// labels for replays, and the bot debug layer (inputs, lines of sight, where a shot would
// go). Colours and fonts come from the active theme's tokens.
import { angleRad, type Layout, type View } from '../kernel/geometry';
import type { Params } from '../kernel/wasm';
import { tok } from './themes';

/** A bullet's whole flight, from the replay scan: ticks and positions. */
export interface BulletPath {
  id: number;
  owner: number;
  ticks: number[];
  xs: number[];
  ys: number[];
}

export interface HitMark {
  tick: number;
  seat: number;
  by: number;
  bounced: boolean;
  x: number;
  y: number;
}

export interface OverlayInput {
  view: View;
  layout: Layout;
  tick: number;
  /** Bullet paths to draw: past part solid, future part dashed. */
  paths?: BulletPath[];
  hits?: HitMark[];
  /** Per seat: move, turn (-1024..1024) and fire of the last step. */
  inputs?: { mv: number; turn: number; fire: boolean }[];
  /** Pairs of seats with a clear line between them. */
  sight?: [number, number][];
  /** Per seat: predicted shot path corners, kernel units. */
  aims?: ([number, number][] | null)[];
}

const GLYPH = ['①', '②', '③', '④'];

export function drawOverlay(canvas: HTMLCanvasElement, o: OverlayInput): void {
  const { layout: L } = o;
  if (canvas.width !== L.W || canvas.height !== L.H) {
    canvas.width = L.W;
    canvas.height = L.H;
  }
  const ctx = canvas.getContext('2d')!;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(0, 0, L.W, L.H);
  const seat = [1, 2, 3, 4].map((i) => tok(`seat-${i}`));
  const ink = tok('overlay-ink') || '#ffffff';
  const font = tok('font-mono') || 'monospace';
  const px = (n: number) => (n * L.dpr) / L.S;
  const P = o.view.P;
  ctx.setTransform(L.S, 0, 0, L.S, L.ox, L.oy);

  // bullet paths
  for (const p of o.paths ?? []) {
    const first = p.ticks[0], last = p.ticks[p.ticks.length - 1];
    if (o.tick < first - 1 || o.tick > last + 30) continue;
    ctx.strokeStyle = seat[p.owner];
    ctx.lineWidth = px(1.5);
    // flown so far
    ctx.globalAlpha = 0.85;
    ctx.setLineDash([]);
    ctx.beginPath();
    let k = 0;
    for (; k < p.ticks.length && p.ticks[k] <= o.tick; k++) {
      if (k === 0) ctx.moveTo(p.xs[k], p.ys[k]);
      else ctx.lineTo(p.xs[k], p.ys[k]);
    }
    ctx.stroke();
    // still to fly
    if (k < p.ticks.length) {
      ctx.globalAlpha = 0.45;
      ctx.setLineDash([px(4), px(4)]);
      ctx.beginPath();
      ctx.moveTo(p.xs[Math.max(0, k - 1)], p.ys[Math.max(0, k - 1)]);
      for (; k < p.ticks.length; k++) ctx.lineTo(p.xs[k], p.ys[k]);
      ctx.stroke();
      // where it ends
      const e = p.ticks.length - 1;
      ctx.setLineDash([]);
      ctx.beginPath();
      ctx.arc(p.xs[e], p.ys[e], P.bulletR * 1.6, 0, Math.PI * 2);
      ctx.stroke();
    }
  }
  ctx.setLineDash([]);
  ctx.globalAlpha = 1;

  // hits so far
  for (const h of o.hits ?? []) {
    if (h.tick > o.tick) continue;
    ctx.strokeStyle = seat[h.seat];
    ctx.lineWidth = px(2);
    const r = P.halfLength * 1.1;
    ctx.beginPath();
    ctx.moveTo(h.x - r, h.y - r); ctx.lineTo(h.x + r, h.y + r);
    ctx.moveTo(h.x + r, h.y - r); ctx.lineTo(h.x - r, h.y + r);
    ctx.stroke();
    ctx.save();
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    const label = h.by < 0 ? `${GLYPH[h.seat]} 被毁` : h.by === h.seat ? `${GLYPH[h.seat]} 自毁${h.bounced ? '（反弹）' : ''}` : `${GLYPH[h.by]}→${GLYPH[h.seat]}${h.bounced ? ' 反弹' : ''}`;
    ctx.font = `600 ${Math.round(11 * L.dpr)}px ${font}`;
    const x = L.ox + (h.x + r) * L.S + 4 * L.dpr, y = L.oy + (h.y - r) * L.S;
    const w = ctx.measureText(label).width;
    ctx.fillStyle = 'rgba(0,0,0,0.6)';
    ctx.fillRect(Math.min(x, L.W - w - 6 * L.dpr) - 3 * L.dpr, y - 9 * L.dpr, w + 6 * L.dpr, 16 * L.dpr);
    ctx.fillStyle = '#fff';
    ctx.textBaseline = 'middle';
    ctx.fillText(label, Math.min(x, L.W - w - 6 * L.dpr), y - 1 * L.dpr);
    ctx.restore();
  }

  // debug: lines of sight, shot predictions, inputs
  const tanks = o.view.cur.tanks;
  for (const [a, b] of o.sight ?? []) {
    ctx.strokeStyle = ink;
    ctx.globalAlpha = 0.35;
    ctx.lineWidth = px(1);
    ctx.setLineDash([px(2), px(5)]);
    ctx.beginPath();
    ctx.moveTo(tanks[a].x, tanks[a].y);
    ctx.lineTo(tanks[b].x, tanks[b].y);
    ctx.stroke();
  }
  ctx.setLineDash([]);
  ctx.globalAlpha = 1;
  (o.aims ?? []).forEach((path, i) => {
    if (!path || path.length < 2) return;
    ctx.strokeStyle = seat[i];
    ctx.globalAlpha = 0.6;
    ctx.lineWidth = px(1.2);
    ctx.setLineDash([px(1.5), px(3)]);
    ctx.beginPath();
    ctx.moveTo(path[0][0], path[0][1]);
    for (const [x, y] of path.slice(1)) ctx.lineTo(x, y);
    ctx.stroke();
    for (const [x, y] of path.slice(1, -1)) {
      ctx.setLineDash([]);
      ctx.beginPath();
      ctx.arc(x, y, px(3), 0, Math.PI * 2);
      ctx.stroke();
    }
  });
  ctx.setLineDash([]);
  ctx.globalAlpha = 1;
  (o.inputs ?? []).forEach((inp, i) => {
    const t = tanks[i];
    if (!t || !t.alive) return;
    drawInput(ctx, P, t.x, t.y, angleRad(t.angle), inp, seat[i], px);
  });
  ctx.setTransform(1, 0, 0, 1, 0, 0);
}

function drawInput(
  ctx: CanvasRenderingContext2D,
  P: Params,
  x: number,
  y: number,
  rad: number,
  inp: { mv: number; turn: number; fire: boolean },
  color: string,
  px: (n: number) => number,
) {
  const r = P.halfLength * 1.9;
  ctx.save();
  ctx.translate(x, y);
  ctx.rotate(rad);
  ctx.strokeStyle = color;
  ctx.fillStyle = color;
  ctx.lineWidth = px(2);
  // move: an arrow along the hull, its length the input
  if (inp.mv !== 0) {
    const len = (inp.mv / 1024) * r;
    ctx.beginPath();
    ctx.moveTo(0, 0);
    ctx.lineTo(len, 0);
    ctx.stroke();
    const d = Math.sign(len) * px(7);
    ctx.beginPath();
    ctx.moveTo(len, 0);
    ctx.lineTo(len - d, px(4));
    ctx.lineTo(len - d, -px(4));
    ctx.closePath();
    ctx.fill();
  }
  // turn: an arc around the tank, clockwise for positive turn (screen down)
  if (inp.turn !== 0) {
    const sweep = (inp.turn / 1024) * 1.2;
    ctx.beginPath();
    ctx.arc(0, 0, r * 0.75, 0, sweep, sweep < 0);
    ctx.stroke();
  }
  if (inp.fire) {
    ctx.beginPath();
    ctx.arc(P.reach, 0, px(6), 0, Math.PI * 2);
    ctx.fill();
  }
  ctx.restore();
}
