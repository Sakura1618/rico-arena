// Theme "蓝图": the arena as a drafting sheet. White technical linework on prussian-blue
// paper, tanks as schematics in coloured pencil, bullet paths left as dashed construction
// lines, hits annotated like a drawing revision.
import { angleRad, bulletsAt, isActive, tankAt, walls, type DrawnTank, type GameEvent, type View } from '../kernel/geometry';
import type { Params } from '../kernel/wasm';
import { makeArms } from './arms';
import { fitBoard, sizeCanvas, type Renderer, type RendererOptions } from './types';

const GLYPH = ['①', '②', '③', '④'];
const MONO = '"IBM Plex Mono", "Noto Sans SC", "Microsoft YaHei", monospace';
const LABEL = '"IBM Plex Sans Condensed", "Noto Sans SC", "Microsoft YaHei", sans-serif';

export function blueprint(canvas: HTMLCanvasElement, o: RendererOptions): Renderer {
  const ctx = canvas.getContext('2d')!;
  const reduce = o.reducedMotion;
  const PAPER = o.tok('paper'), PAPER_DEEP = o.tok('paper-deep'), INK = o.tok('ink');
  const PENCIL = [o.tok('seat-1'), o.tok('seat-2'), o.tok('seat-3'), o.tok('seat-4')];
  const arms = makeArms({ seat: PENCIL, ink: INK, face: 'rgba(12,42,74,0.95)', edge: INK, glow: 0, light: false });

  // ---- view transform: kernel units -> device pixels -----------------------------------------
  const box = { W: 0, H: 0, dpr: 1 };
  let S = 1, ox = 0, oy = 0;
  let mapLayer: HTMLCanvasElement | null = null;
  let mapId = -1;
  let revealAt = 0;
  function fit(view: View) {
    const resized = sizeCanvas(canvas, box);
    const s = view.cur;
    if (resized || s.map !== mapId || !mapLayer) {
      ({ S, ox, oy } = fitBoard(s.cols, s.rows, view.P.cell, box.W, box.H, 34 * box.dpr, 6 * box.dpr));
      mapId = s.map;
      mapLayer = buildMap(view);
    }
  }
  const px = (n: number) => n / S;

  // ---- the static sheet ---------------------------------------------------------------------
  function buildMap(view: View): HTMLCanvasElement {
    const { W, H, dpr } = box;
    const s = view.cur, P = view.P, C = P.cell;
    const off = document.createElement('canvas');
    off.width = W;
    off.height = H;
    const g = off.getContext('2d')!;
    const grad = g.createRadialGradient(W / 2, H / 2, Math.min(W, H) * 0.2, W / 2, H / 2, Math.max(W, H) * 0.75);
    grad.addColorStop(0, PAPER);
    grad.addColorStop(1, PAPER_DEEP);
    g.fillStyle = grad;
    g.fillRect(0, 0, W, H);
    g.fillStyle = 'rgba(234,243,255,0.035)';
    for (let i = 0; i < (W * H) / 900; i++) g.fillRect(Math.random() * W, Math.random() * H, dpr, dpr * (1 + Math.random() * 2));
    // graph paper over the whole sheet
    const minor = (C / 4) * S;
    g.strokeStyle = 'rgba(234,243,255,0.05)';
    g.lineWidth = 1;
    g.beginPath();
    for (let x = ox % minor; x < W; x += minor) { g.moveTo(Math.round(x) + 0.5, 0); g.lineTo(Math.round(x) + 0.5, H); }
    for (let y = oy % minor; y < H; y += minor) { g.moveTo(0, Math.round(y) + 0.5); g.lineTo(W, Math.round(y) + 0.5); }
    g.stroke();

    g.setTransform(S, 0, 0, S, ox, oy);
    // board cells: major grid on the drawing, cross-hatch where the arena has no floor
    for (let r = 0; r < s.rows; r++) {
      for (let c = 0; c < s.cols; c++) {
        if (isActive(s, c, r)) {
          g.strokeStyle = 'rgba(173,214,255,0.18)';
          g.lineWidth = px(1);
          g.strokeRect(c * C, r * C, C, C);
        } else {
          g.save();
          g.beginPath();
          g.rect(c * C, r * C, C, C);
          g.clip();
          g.strokeStyle = 'rgba(234,243,255,0.16)';
          g.lineWidth = px(1);
          g.beginPath();
          const step = C / 7;
          for (let k = -C; k < 2 * C; k += step) { g.moveTo(c * C + k, r * C); g.lineTo(c * C + k + C, r * C + C); }
          g.stroke();
          g.restore();
        }
      }
    }
    // zone markers along the edges, as on a drawing frame
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.fillStyle = 'rgba(234,243,255,0.55)';
    g.font = `400 ${Math.round(11 * dpr)}px ${MONO}`;
    g.textAlign = 'center';
    g.textBaseline = 'bottom';
    for (let c = 0; c < s.cols; c++) g.fillText(String.fromCharCode(65 + c), ox + (c + 0.5) * C * S, oy - 8 * dpr);
    g.textAlign = 'right';
    g.textBaseline = 'middle';
    for (let r = 0; r < s.rows; r++) g.fillText(String(r + 1), ox - 9 * dpr, oy + (r + 0.5) * C * S);
    g.strokeStyle = 'rgba(234,243,255,0.4)';
    g.lineWidth = 1;
    g.beginPath();
    for (let c = 0; c <= s.cols; c++) { const x = Math.round(ox + c * C * S) + 0.5; g.moveTo(x, oy - 6 * dpr); g.lineTo(x, oy - 2 * dpr); }
    for (let r = 0; r <= s.rows; r++) { const y = Math.round(oy + r * C * S) + 0.5; g.moveTo(ox - 6 * dpr, y); g.lineTo(ox - 2 * dpr, y); }
    g.stroke();

    // walls: solid section with a hairline outline and short end ticks
    g.setTransform(S, 0, 0, S, ox, oy);
    const half = P.wall / 2;
    const ws = walls(s, P);
    g.fillStyle = INK;
    for (const w of ws) {
      if (w.horizontal) g.fillRect(w.x0 - half, w.y0 - half, w.x1 - w.x0 + 2 * half, 2 * half);
      else g.fillRect(w.x0 - half, w.y0 - half, 2 * half, w.y1 - w.y0 + 2 * half);
    }
    g.strokeStyle = 'rgba(234,243,255,0.5)';
    g.lineWidth = px(1);
    g.beginPath();
    const t = half + px(5);
    for (const w of ws) {
      if (w.horizontal) { g.moveTo(w.x0, w.y0 - t); g.lineTo(w.x0, w.y0 + t); g.moveTo(w.x1, w.y1 - t); g.lineTo(w.x1, w.y1 + t); }
      else { g.moveTo(w.x0 - t, w.y0); g.lineTo(w.x0 + t, w.y0); g.moveTo(w.x1 - t, w.y1); g.lineTo(w.x1 + t, w.y1); }
    }
    g.stroke();
    return off;
  }

  // ---- marks that come and go ----------------------------------------------------------------
  const traces = new Map<number, { owner: number; pts: number[]; gone: number }>();
  const fx: { kind: 'fire' | 'bounce' | 'destroy'; x: number; y: number; t0: number; seat: number; angle: number }[] = [];
  let marks: { x: number; y: number; seat: number; by: number; time: number; seed: number }[] = [];
  let tick = -1;
  let lastPlay = 0;
  function event(e: GameEvent) {
    const now = performance.now();
    if (e.type === 'roundStart') {
      traces.clear();
      fx.length = 0;
      marks = [];
      revealAt = now;
      tick = -1;
      arms.reset();
    } else if (e.type === 'fire') {
      fx.push({ kind: 'fire', x: e.x, y: e.y, t0: now, seat: e.seat, angle: e.angle });
    } else if (e.type === 'bounce') {
      fx.push({ kind: 'bounce', x: e.x, y: e.y, t0: now, seat: e.owner, angle: 0 });
    } else if (e.type === 'destroy') {
      fx.push({ kind: 'destroy', x: e.x, y: e.y, t0: now, seat: e.seat, angle: 0 });
      marks.push({ x: e.x, y: e.y, seat: e.seat, by: e.by, time: lastPlay / 60, seed: Math.random() * 1000 });
    }
  }

  function recordTraces(view: View) {
    const s = view.cur;
    if (s.tick === tick) return;
    if (s.tick < tick) traces.clear(); // a replay jumped back
    tick = s.tick;
    const seen = new Set<number>();
    for (const b of s.bullets) {
      if (b.kind > 1) continue; // weapon projectiles get no construction lines
      seen.add(b.id);
      let t = traces.get(b.id);
      if (!t) { t = { owner: b.owner, pts: [], gone: 0 }; traces.set(b.id, t); }
      t.pts.push(b.x, b.y);
      if (t.pts.length > 240) t.pts.splice(0, 2);
    }
    const now = performance.now();
    for (const [id, t] of traces) {
      if (!seen.has(id) && !t.gone) t.gone = now;
      if (t.gone && now - t.gone > 700) traces.delete(id);
    }
  }

  // ---- drawing ---------------------------------------------------------------------------------
  function drawTraces(now: number, live: Map<number, { x: number; y: number }>) {
    ctx.setLineDash([px(5), px(4)]);
    ctx.lineWidth = px(1.2);
    for (const [id, t] of traces) {
      const fade = t.gone ? Math.max(0, 1 - (now - t.gone) / 700) : 1;
      ctx.globalAlpha = 0.55 * fade;
      ctx.strokeStyle = PENCIL[t.owner];
      ctx.beginPath();
      ctx.moveTo(t.pts[0], t.pts[1]);
      for (let i = 2; i < t.pts.length; i += 2) ctx.lineTo(t.pts[i], t.pts[i + 1]);
      if (!t.gone) {
        const b = live.get(id);
        if (b) ctx.lineTo(b.x, b.y);
      }
      ctx.stroke();
    }
    ctx.setLineDash([]);
    ctx.globalAlpha = 1;
  }

  function drawMarks(P: Params) {
    const { W, dpr } = box;
    for (const m of marks) {
      // an erased smudge: a pale scribble where the drawing was rubbed out
      ctx.fillStyle = 'rgba(234,243,255,0.07)';
      ctx.beginPath();
      ctx.ellipse(m.x, m.y, P.halfLength * 1.35, P.halfWidth * 1.5, m.seed % 6.28, 0, Math.PI * 2);
      ctx.fill();
      ctx.strokeStyle = 'rgba(234,243,255,0.25)';
      ctx.lineWidth = px(1);
      ctx.beginPath();
      let rs = m.seed;
      for (let i = 0; i < 9; i++) {
        rs = (rs * 9301 + 49297) % 233280;
        const a = (rs / 233280) * Math.PI * 2;
        const rr = P.halfLength * (0.3 + ((rs * 7) % 100) / 140);
        const x = m.x + Math.cos(a) * rr, y = m.y + Math.sin(a) * rr * 0.7;
        if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
      }
      ctx.stroke();
      // revision cloud tag with a leader line
      const lx = m.x + P.halfLength * 1.6, ly = m.y - P.halfLength * 1.6;
      ctx.strokeStyle = PENCIL[m.seat];
      ctx.beginPath();
      ctx.moveTo(m.x + P.halfLength * 0.5, m.y - P.halfLength * 0.5);
      ctx.lineTo(lx, ly);
      ctx.lineTo(lx + px(8), ly);
      ctx.stroke();
      ctx.save();
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      const text = m.by >= 0 && m.by !== m.seat ? `${GLYPH[m.seat]} 被 ${GLYPH[m.by]} 击毁 · ${m.time.toFixed(1)} s`
        : m.by === m.seat ? `${GLYPH[m.seat]} 被自己的反弹击毁 · ${m.time.toFixed(1)} s` : `${GLYPH[m.seat]} 击毁 · ${m.time.toFixed(1)} s`;
      ctx.font = `600 ${Math.round(11 * dpr)}px ${LABEL}`;
      ctx.textBaseline = 'middle';
      const tw = ctx.measureText(text).width;
      // near the right edge the tag goes to the left of the mark instead of off the sheet
      let x = ox + (lx + px(10)) * S;
      if (x + tw + 6 * dpr > W) x = Math.max(4 * dpr, ox + (m.x - P.halfLength * 1.6) * S - tw - 10 * dpr);
      const y = oy + ly * S;
      ctx.fillStyle = 'rgba(12,42,74,0.85)';
      ctx.fillRect(x - 3 * dpr, y - 8 * dpr, tw + 6 * dpr, 16 * dpr);
      ctx.fillStyle = INK;
      ctx.fillText(text, x, y);
      ctx.restore();
    }
  }

  function drawTank(P: Params, t: DrawnTank, i: number, weapon: number) {
    const { dpr } = box;
    ctx.save();
    ctx.translate(t.x, t.y);
    ctx.rotate(t.rad);
    const hl = P.halfLength, hw = P.halfWidth;
    ctx.fillStyle = 'rgba(12,42,74,0.92)';
    ctx.fillRect(-hl, -hw, 2 * hl, 2 * hw);
    ctx.lineWidth = px(1.6);
    ctx.strokeStyle = PENCIL[i];
    ctx.strokeRect(-hl, -hw, 2 * hl, 2 * hw);
    // tracks
    ctx.lineWidth = px(1);
    ctx.strokeStyle = 'rgba(234,243,255,0.45)';
    ctx.beginPath();
    for (const k of [-0.62, 0.62]) { ctx.moveTo(-hl, k * hw); ctx.lineTo(hl, k * hw); }
    for (let x = -hl + hl / 4; x < hl; x += hl / 4) { ctx.moveTo(x, -hw); ctx.lineTo(x, -0.62 * hw); ctx.moveTo(x, hw); ctx.lineTo(x, 0.62 * hw); }
    ctx.stroke();
    // turret and barrel
    ctx.lineWidth = px(1.6);
    ctx.strokeStyle = PENCIL[i];
    ctx.beginPath();
    ctx.arc(0, 0, hw * 0.52, 0, Math.PI * 2);
    ctx.stroke();
    ctx.strokeRect(hw * 0.5, -P.barrelHalf, P.reach - hw * 0.5, 2 * P.barrelHalf);
    // centre mark
    ctx.strokeStyle = INK;
    ctx.lineWidth = px(1);
    ctx.beginPath();
    ctx.moveTo(-px(4), 0); ctx.lineTo(px(4), 0); ctx.moveTo(0, -px(4)); ctx.lineTo(0, px(4));
    ctx.stroke();
    arms.turret(ctx, P, weapon, px);
    ctx.restore();
    // seat numeral in a balloon, upright
    ctx.save();
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    const bx = ox + (t.x - hl * 1.15) * S, by = oy + (t.y - hl * 1.15) * S, r = 8.5 * dpr;
    ctx.fillStyle = 'rgba(12,42,74,0.9)';
    ctx.strokeStyle = PENCIL[i];
    ctx.lineWidth = 1.2 * dpr;
    ctx.beginPath();
    ctx.arc(bx, by, r, 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();
    ctx.fillStyle = INK;
    ctx.font = `600 ${Math.round(11 * dpr)}px ${MONO}`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(String(i + 1), bx, by + 0.5 * dpr);
    ctx.restore();
  }

  function drawFx(P: Params, now: number) {
    for (let k = fx.length - 1; k >= 0; k--) {
      const f = fx[k];
      const age = now - f.t0;
      const life = f.kind === 'destroy' ? 650 : f.kind === 'bounce' ? 900 : 180;
      if (age > life) { fx.splice(k, 1); continue; }
      const a = 1 - age / life;
      ctx.globalAlpha = a;
      ctx.strokeStyle = f.kind === 'bounce' ? INK : PENCIL[f.seat];
      ctx.lineWidth = px(1.2);
      if (f.kind === 'fire') {
        const rad = angleRad(f.angle);
        ctx.beginPath();
        for (const d of [-0.5, 0, 0.5]) {
          const ang = rad + d;
          ctx.moveTo(f.x + Math.cos(ang) * px(3), f.y + Math.sin(ang) * px(3));
          ctx.lineTo(f.x + Math.cos(ang) * px(11), f.y + Math.sin(ang) * px(11));
        }
        ctx.stroke();
      } else if (f.kind === 'bounce') {
        // a small angle mark, as when dimensioning an angle
        ctx.beginPath();
        ctx.arc(f.x, f.y, px(7), 0, Math.PI * 1.5);
        ctx.stroke();
        ctx.beginPath();
        ctx.moveTo(f.x - px(10), f.y); ctx.lineTo(f.x + px(10), f.y);
        ctx.moveTo(f.x, f.y - px(10)); ctx.lineTo(f.x, f.y + px(10));
        ctx.stroke();
      } else if (!reduce) {
        // compass circle drawn out from the hit
        ctx.setLineDash([px(6), px(4)]);
        ctx.beginPath();
        ctx.arc(f.x, f.y, P.halfLength * (1 + 2.2 * (1 - a)), -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * Math.min(1, age / 300));
        ctx.stroke();
        ctx.setLineDash([]);
      }
    }
    ctx.globalAlpha = 1;
  }

  function frame(view: View) {
    const now = view.now;
    lastPlay = view.cur.playTicks;
    fit(view);
    recordTraces(view);
    const { W, H, dpr } = box;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, W, H);
    // the sheet is drawn in from left to right at the start of a round, like a pen plotter
    const reveal = reduce ? 1 : Math.min(1, (now - revealAt) / 650);
    if (reveal < 1) {
      ctx.fillStyle = PAPER_DEEP;
      ctx.fillRect(0, 0, W, H);
      ctx.save();
      ctx.beginPath();
      ctx.rect(0, 0, W * reveal, H);
      ctx.clip();
      ctx.drawImage(mapLayer!, 0, 0);
      ctx.restore();
      ctx.strokeStyle = INK;
      ctx.lineWidth = 1.5 * dpr;
      ctx.beginPath();
      ctx.moveTo(W * reveal, 0);
      ctx.lineTo(W * reveal, H);
      ctx.stroke();
    } else {
      ctx.drawImage(mapLayer!, 0, 0);
    }
    const P = view.P;
    ctx.setTransform(S, 0, 0, S, ox, oy);
    drawMarks(P);
    ctx.setTransform(S, 0, 0, S, ox, oy);
    const bullets = bulletsAt(view);
    drawTraces(now, new Map(bullets.map((b) => [b.id, b])));
    arms.crates(ctx, view, px);
    arms.mines(ctx, view, px);
    arms.shots(ctx, view, px, dpr);
    for (const b of bullets) {
      if (b.kind > 1) continue;
      ctx.fillStyle = PENCIL[b.owner];
      ctx.strokeStyle = INK;
      ctx.lineWidth = px(1);
      ctx.beginPath();
      ctx.arc(b.x, b.y, P.bulletR, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    }
    const drawn = [];
    for (let i = 0; i < view.cur.players; i++) {
      const t = tankAt(view, i);
      drawn.push(t);
      if (t.alive) drawTank(P, t, i, view.cur.tanks[i].held[0]);
      ctx.setTransform(S, 0, 0, S, ox, oy);
    }
    arms.shields(ctx, view, px, drawn);
    arms.sights(ctx, view, px);
    drawFx(P, now);
    ctx.setTransform(1, 0, 0, 1, 0, 0);
  }

  return {
    frame,
    event,
    layout: () => ({ S, ox, oy, dpr: box.dpr, W: box.W, H: box.H }),
    dispose() {
      mapLayer = null;
    },
  };
}
