// Theme "沙盘": a toy board on a workshop table in daylight. Felt mat, raised wooden blocks
// lit from the top left, enamel toy tanks with numbered stickers, steel ball bearings for
// bullets; a hit pops into paper confetti and the toy tips over.
import { angleRad, bulletsAt, isActive, tankAt, walls, type GameEvent, type View } from '../kernel/geometry';
import type { Params } from '../kernel/wasm';
import { makeArms } from './arms';
import { fitBoard, sizeCanvas, type Renderer, type RendererOptions } from './types';

const ROUND = '"Fredoka", "ZCOOL KuaiLe", "Microsoft YaHei", sans-serif';
const rgb = (hex: string) => { const n = parseInt(hex.slice(1), 16); return [n >> 16, (n >> 8) & 255, n & 255]; };
const shade = (hex: string, k: number) => {
  const [r, g, b] = rgb(hex);
  const f = (v: number) => Math.max(0, Math.min(255, Math.round(k > 0 ? v + (255 - v) * k : v * (1 + k))));
  return `rgb(${f(r)},${f(g)},${f(b)})`;
};

export function diorama(canvas: HTMLCanvasElement, o: RendererOptions): Renderer {
  const ctx = canvas.getContext('2d')!;
  const reduce = o.reducedMotion;
  const ENAMEL = [o.tok('seat-1'), o.tok('seat-2'), o.tok('seat-3'), o.tok('seat-4')];
  const FELT = o.tok('felt');
  const arms = makeArms({ seat: ENAMEL, ink: '#3a2a1c', face: '#f1dfb8', edge: '#7a5634', glow: 0, light: false });

  const box = { W: 0, H: 0, dpr: 1 };
  let S = 1, ox = 0, oy = 0;
  let mapLayer: HTMLCanvasElement | null = null;
  let mapId = -1;
  function fit(view: View) {
    const resized = sizeCanvas(canvas, box);
    const s = view.cur;
    if (resized || s.map !== mapId || !mapLayer) {
      ({ S, ox, oy } = fitBoard(s.cols, s.rows, view.P.cell, box.W, box.H, 26 * box.dpr));
      mapId = s.map;
      mapLayer = buildMap(view);
    }
  }
  const px = (n: number) => n / S;

  // ---- the board: felt mat on the table, wooden blocks for walls ---------------------------
  function buildMap(view: View): HTMLCanvasElement {
    const { W, H, dpr } = box;
    const s = view.cur, P = view.P, C = P.cell;
    const off = document.createElement('canvas');
    off.width = W;
    off.height = H;
    const g = off.getContext('2d')!;
    // the mat sits on the table (the page background shows around it); cast its shadow
    g.setTransform(S, 0, 0, S, ox, oy);
    g.save();
    g.shadowColor = 'rgba(0,0,0,0.45)';
    g.shadowBlur = 14 * dpr;
    g.shadowOffsetX = 4 * dpr;
    g.shadowOffsetY = 6 * dpr;
    g.fillStyle = FELT;
    for (let r = 0; r < s.rows; r++) for (let c = 0; c < s.cols; c++) if (isActive(s, c, r)) g.fillRect(c * C - px(0.5), r * C - px(0.5), C + px(1), C + px(1));
    g.restore();
    // felt fibres
    g.save();
    g.beginPath();
    for (let r = 0; r < s.rows; r++) for (let c = 0; c < s.cols; c++) if (isActive(s, c, r)) g.rect(c * C, r * C, C, C);
    g.clip();
    g.setTransform(1, 0, 0, 1, 0, 0);
    const n = (s.cols * s.rows * C * C * S * S) / 60;
    for (let i = 0; i < n; i++) {
      g.fillStyle = Math.random() < 0.5 ? 'rgba(255,255,255,0.05)' : 'rgba(0,0,0,0.07)';
      g.fillRect(ox + Math.random() * s.cols * C * S, oy + Math.random() * s.rows * C * S, dpr * (0.6 + Math.random()), dpr * (0.6 + Math.random()));
    }
    // a faint printed grid on the mat
    g.setTransform(S, 0, 0, S, ox, oy);
    g.strokeStyle = 'rgba(255,255,255,0.06)';
    g.lineWidth = px(1);
    g.beginPath();
    for (let c = 1; c < s.cols; c++) { g.moveTo(c * C, 0); g.lineTo(c * C, s.rows * C); }
    for (let r = 1; r < s.rows; r++) { g.moveTo(0, r * C); g.lineTo(s.cols * C, r * C); }
    g.stroke();
    g.restore();
    // stitched hem along the mat's outer edge
    g.setTransform(S, 0, 0, S, ox, oy);
    g.strokeStyle = 'rgba(240,226,196,0.55)';
    g.lineWidth = px(1.2);
    g.setLineDash([px(4), px(3)]);
    g.beginPath();
    const inset = px(5);
    for (let r = 0; r < s.rows; r++) {
      for (let c = 0; c < s.cols; c++) {
        if (!isActive(s, c, r)) continue;
        if (!isActive(s, c, r - 1)) { g.moveTo(c * C, r * C + inset); g.lineTo((c + 1) * C, r * C + inset); }
        if (!isActive(s, c, r + 1)) { g.moveTo(c * C, (r + 1) * C - inset); g.lineTo((c + 1) * C, (r + 1) * C - inset); }
        if (!isActive(s, c - 1, r)) { g.moveTo(c * C + inset, r * C); g.lineTo(c * C + inset, (r + 1) * C); }
        if (!isActive(s, c + 1, r)) { g.moveTo((c + 1) * C - inset, r * C); g.lineTo((c + 1) * C - inset, (r + 1) * C); }
      }
    }
    g.stroke();
    g.setLineDash([]);

    // wooden blocks: soft shadow to the lower right, a darker south face, a lit top
    const half = P.wall / 2, h = Math.max(P.wall * 0.9, px(3));
    const rects = walls(s, P).map((w) => (w.horizontal
      ? [w.x0 - half, w.y0 - half, w.x1 - w.x0 + 2 * half, 2 * half]
      : [w.x0 - half, w.y0 - half, 2 * half, w.y1 - w.y0 + 2 * half]));
    g.save();
    g.shadowColor = 'rgba(0,0,0,0.42)';
    g.shadowBlur = 6 * dpr;
    g.shadowOffsetX = 4 * dpr;
    g.shadowOffsetY = 5 * dpr;
    g.fillStyle = '#9b6c3c';
    for (const [x, y, w, hh] of rects) g.fillRect(x, y, w, hh + h);
    g.restore();
    g.fillStyle = '#a8773f';
    for (const [x, y, w, hh] of rects) g.fillRect(x, y + h * 0.4, w, hh + h * 0.6);
    for (const [x, y, w, hh] of rects) {
      const gr = g.createLinearGradient(x, y, x + w, y + hh);
      gr.addColorStop(0, '#f1d39d');
      gr.addColorStop(1, '#dcb172');
      g.fillStyle = gr;
      g.fillRect(x, y, w, hh);
    }
    g.strokeStyle = 'rgba(255,248,230,0.7)';
    g.lineWidth = px(1);
    g.beginPath();
    for (const [x, y, w, hh] of rects) { g.moveTo(x, y + hh); g.lineTo(x, y); g.lineTo(x + w, y); }
    g.stroke();
    return off;
  }

  // ---- effects -------------------------------------------------------------------------------
  const puffs: { x: number; y: number; t0: number; life: number; r: number; color: string }[] = [];
  const confetti: { x: number; y: number; vx: number; vy: number; rot: number; vr: number; color: string; age: number; life: number }[] = [];
  let wrecks: { x: number; y: number; angle: number; seat: number; tip: number; t0: number }[] = [];
  const fireAt = [-1e9, -1e9, -1e9, -1e9];
  function event(e: GameEvent) {
    const now = performance.now();
    if (e.type === 'roundStart') {
      puffs.length = confetti.length = 0;
      wrecks = [];
      arms.reset();
    } else if (e.type === 'fire') {
      fireAt[e.seat] = now;
      puffs.push({ x: e.x, y: e.y, t0: now, life: 320, r: 0.55, color: '235,228,214' });
    } else if (e.type === 'bounce') {
      for (let k = 0; k < 3; k++) puffs.push({ x: e.x + (Math.random() - 0.5) * 30000, y: e.y + (Math.random() - 0.5) * 30000, t0: now, life: 380, r: 0.28, color: '228,210,176' });
    } else if (e.type === 'destroy') {
      wrecks.push({ x: e.x, y: e.y, angle: e.angle, seat: e.seat, tip: Math.random() < 0.5 ? 1 : -1, t0: now });
      puffs.push({ x: e.x, y: e.y, t0: now, life: 700, r: 1.6, color: '250,248,242' });
      const n = reduce ? 8 : 34;
      for (let k = 0; k < n; k++) {
        const a = Math.random() * Math.PI * 2, v = 0.5 + Math.random() * 1.6;
        confetti.push({ x: e.x, y: e.y, vx: Math.cos(a) * v, vy: Math.sin(a) * v, rot: Math.random() * 6, vr: (Math.random() - 0.5) * 0.4,
          color: k % 3 === 0 ? '#fff6e6' : k % 3 === 1 ? ENAMEL[e.seat] : '#f2c14e', age: 0, life: 1100 + Math.random() * 500 });
      }
    } else if (e.type === 'respawn') {
      wrecks = wrecks.filter((w) => w.seat !== e.seat);
    }
  }

  // ---- toys ----------------------------------------------------------------------------------
  function roundRect(x: number, y: number, w: number, h: number, r: number) {
    ctx.beginPath();
    ctx.roundRect(x, y, w, h, r);
    ctx.fill();
  }
  function toy(P: Params, x: number, y: number, rad: number, i: number, squash: number, dark: boolean) {
    const { dpr } = box;
    const hl = P.halfLength, hw = P.halfWidth, col = ENAMEL[i];
    ctx.save();
    ctx.translate(x, y);
    // shadow on the felt, toward the lower right
    ctx.fillStyle = 'rgba(0,0,0,0.3)';
    ctx.beginPath();
    ctx.ellipse(hw * 0.32, hw * 0.42, hl * 1.08, hw * 1.08, rad, 0, Math.PI * 2);
    ctx.fill();
    ctx.rotate(rad);
    ctx.scale(squash, 1 / squash);
    // tracks
    ctx.fillStyle = dark ? '#2b2622' : '#3a332d';
    for (const sy of [-1, 1]) roundRect(-hl, sy > 0 ? hw * 0.55 : -hw, 2 * hl, hw * 0.45, hw * 0.18);
    ctx.strokeStyle = 'rgba(255,255,255,0.12)';
    ctx.lineWidth = px(1);
    ctx.beginPath();
    for (let tx = -hl + hl / 5; tx < hl; tx += hl / 5) { ctx.moveTo(tx, -hw); ctx.lineTo(tx, -hw * 0.55); ctx.moveTo(tx, hw); ctx.lineTo(tx, hw * 0.55); }
    ctx.stroke();
    // enamel hull
    const gr = ctx.createLinearGradient(-hl, -hw, hl, hw);
    gr.addColorStop(0, shade(col, dark ? -0.35 : 0.25));
    gr.addColorStop(0.55, dark ? shade(col, -0.45) : col);
    gr.addColorStop(1, shade(col, dark ? -0.6 : -0.3));
    ctx.fillStyle = gr;
    roundRect(-hl * 0.92, -hw * 0.72, hl * 1.84, hw * 1.44, hw * 0.3);
    // barrel
    ctx.fillStyle = shade(col, dark ? -0.6 : -0.35);
    roundRect(0, -P.barrelHalf, P.reach, 2 * P.barrelHalf, P.barrelHalf);
    // turret dome with a highlight
    const tg = ctx.createRadialGradient(-hw * 0.18, -hw * 0.2, hw * 0.05, 0, 0, hw * 0.6);
    tg.addColorStop(0, shade(col, dark ? -0.2 : 0.55));
    tg.addColorStop(1, shade(col, dark ? -0.5 : -0.15));
    ctx.fillStyle = tg;
    ctx.beginPath();
    ctx.arc(0, 0, hw * 0.58, 0, Math.PI * 2);
    ctx.fill();
    ctx.restore();
    if (dark) return;
    // numbered sticker, upright
    ctx.save();
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    const sx = ox + x * S, sy = oy + y * S, r = Math.max(7 * dpr, P.halfWidth * 0.42 * S);
    ctx.fillStyle = '#fffaf0';
    ctx.beginPath();
    ctx.arc(sx, sy, r, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = '#3a2718';
    ctx.font = `700 ${Math.round(r * 1.25)}px ${ROUND}`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(String(i + 1), sx, sy + r * 0.06);
    ctx.restore();
  }

  let lastNow = 0;
  function frame(view: View) {
    const now = view.now, P = view.P;
    const dt = lastNow ? Math.min(50, now - lastNow) : 16.7;
    lastNow = now;
    fit(view);
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, box.W, box.H);
    ctx.drawImage(mapLayer!, 0, 0);
    ctx.setTransform(S, 0, 0, S, ox, oy);
    // wrecks: the toy tipped on its side, settling with a little bounce
    for (const w of wrecks) {
      const age = now - w.t0;
      const settle = reduce ? 1 : Math.min(1, age / 380);
      const wob = reduce ? 0 : Math.sin(settle * Math.PI * 2.5) * (1 - settle) * 0.25;
      toy(P, w.x, w.y, angleRad(w.angle) + w.tip * (Math.PI / 2) * settle + wob, w.seat, 1, true);
      ctx.setTransform(S, 0, 0, S, ox, oy);
    }
    arms.crates(ctx, view, px);
    arms.mines(ctx, view, px);
    arms.shots(ctx, view, px, box.dpr);
    // ball bearings
    for (const b of bulletsAt(view)) {
      if (b.kind > 1) continue;
      ctx.fillStyle = 'rgba(0,0,0,0.3)';
      ctx.beginPath();
      ctx.arc(b.x + P.bulletR * 0.5, b.y + P.bulletR * 0.7, P.bulletR, 0, Math.PI * 2);
      ctx.fill();
      const gr = ctx.createRadialGradient(b.x - P.bulletR * 0.35, b.y - P.bulletR * 0.4, P.bulletR * 0.1, b.x, b.y, P.bulletR);
      gr.addColorStop(0, '#ffffff');
      gr.addColorStop(0.45, '#c9ced4');
      gr.addColorStop(1, '#5d646c');
      ctx.fillStyle = gr;
      ctx.beginPath();
      ctx.arc(b.x, b.y, P.bulletR, 0, Math.PI * 2);
      ctx.fill();
    }
    const drawn = [];
    for (let i = 0; i < view.cur.players; i++) {
      const t = tankAt(view, i);
      drawn.push(t);
      if (!t.alive) continue;
      const fa = now - fireAt[i];
      const squash = reduce || fa > 140 ? 1 : 1 - 0.12 * Math.sin((fa / 140) * Math.PI);
      toy(P, t.x, t.y, t.rad, i, squash, false);
      ctx.setTransform(S, 0, 0, S, ox, oy);
      ctx.translate(t.x, t.y);
      ctx.rotate(t.rad);
      arms.turret(ctx, P, view.cur.tanks[i].held[0], px);
      ctx.setTransform(S, 0, 0, S, ox, oy);
    }
    arms.shields(ctx, view, px, drawn);
    arms.sights(ctx, view, px);
    // puffs and confetti
    for (let k = puffs.length - 1; k >= 0; k--) {
      const p = puffs[k], age = now - p.t0;
      if (age > p.life) { puffs.splice(k, 1); continue; }
      const q = age / p.life;
      ctx.fillStyle = `rgba(${p.color},${0.75 * (1 - q)})`;
      for (const [dx, dy, k2] of [[0, 0, 1], [0.5, -0.3, 0.7], [-0.45, 0.25, 0.75]]) {
        ctx.beginPath();
        ctx.arc(p.x + dx * P.halfWidth * p.r, p.y + dy * P.halfWidth * p.r, P.halfWidth * p.r * k2 * (0.5 + q), 0, Math.PI * 2);
        ctx.fill();
      }
    }
    const k60 = dt / 16.7;
    for (let k = confetti.length - 1; k >= 0; k--) {
      const c = confetti[k];
      c.age += dt;
      if (c.age > c.life) { confetti.splice(k, 1); continue; }
      const slow = Math.max(0, 1 - c.age / 500);
      c.x += c.vx * P.cell * 0.012 * slow * k60;
      c.y += c.vy * P.cell * 0.012 * slow * k60;
      c.rot += c.vr * slow * k60;
      ctx.save();
      ctx.translate(c.x, c.y);
      ctx.rotate(c.rot);
      ctx.globalAlpha = Math.min(1, (c.life - c.age) / 300);
      ctx.fillStyle = c.color;
      ctx.fillRect(-P.bulletR * 1.2, -P.bulletR * 0.6, P.bulletR * 2.4, P.bulletR * 1.2);
      ctx.restore();
    }
    ctx.globalAlpha = 1;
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
