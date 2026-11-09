// Style C, "沙盘": a toy board on a workshop table in daylight. Felt mat, raised wooden
// blocks lit from the top left, enamel toy tanks with numbered stickers, steel ball
// bearings for bullets; a hit pops into paper confetti and the toy tips over.
(async () => {
  'use strict';
  const $ = (id) => document.getElementById(id);
  const canvas = $('view');
  const ctx = canvas.getContext('2d');
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const css = getComputedStyle(document.documentElement);
  const tok = (n) => css.getPropertyValue(`--${n}`).trim();
  const ENAMEL = [tok('enamel-1'), tok('enamel-2'), tok('enamel-3'), tok('enamel-4')];
  const FELT = tok('felt');
  const ROUND = 'Fredoka, "Microsoft YaHei", sans-serif';

  const rgb = (hex) => { const n = parseInt(hex.slice(1), 16); return [n >> 16, (n >> 8) & 255, n & 255]; };
  const shade = (hex, k) => { const [r, g, b] = rgb(hex); const f = (v) => Math.max(0, Math.min(255, Math.round(k > 0 ? v + (255 - v) * k : v * (1 + k)))); return `rgb(${f(r)},${f(g)},${f(b)})`; };

  let W = 0, H = 0, dpr = 1, S = 1, ox = 0, oy = 0, cols = 0, rows = 0;
  let mapLayer = null;
  function fit(view) {
    const r = canvas.getBoundingClientRect();
    dpr = devicePixelRatio || 1;
    const w = Math.max(1, Math.round(r.width * dpr)), h = Math.max(1, Math.round(r.height * dpr));
    const s = view.cur;
    if (w !== W || h !== H || s.cols !== cols || s.rows !== rows || !mapLayer) {
      W = canvas.width = w;
      H = canvas.height = h;
      cols = s.cols;
      rows = s.rows;
      const C = view.P.cell, m = 26 * dpr;
      S = Math.min((W - 2 * m) / (cols * C), (H - 2 * m) / (rows * C));
      ox = (W - cols * C * S) / 2;
      oy = (H - rows * C * S) / 2;
      mapLayer = buildMap(view);
    }
  }
  const px = (n) => n / S;

  // ---- the board: felt mat on the table, wooden blocks for walls -------------------------
  function buildMap(view) {
    const s = view.cur, P = view.P, C = P.cell;
    const off = document.createElement('canvas');
    off.width = W;
    off.height = H;
    const g = off.getContext('2d');
    // the mat sits on the table (the page background shows around it); cast its shadow
    g.setTransform(S, 0, 0, S, ox, oy);
    g.save();
    g.shadowColor = 'rgba(0,0,0,0.45)';
    g.shadowBlur = 14 * dpr;
    g.shadowOffsetX = 4 * dpr;
    g.shadowOffsetY = 6 * dpr;
    g.fillStyle = FELT;
    for (let r = 0; r < s.rows; r++) for (let c = 0; c < s.cols; c++) if (RicoArena.isActive(s, c, r)) g.fillRect(c * C - px(0.5), r * C - px(0.5), C + px(1), C + px(1));
    g.restore();
    // felt fibres
    g.save();
    g.beginPath();
    for (let r = 0; r < s.rows; r++) for (let c = 0; c < s.cols; c++) if (RicoArena.isActive(s, c, r)) g.rect(c * C, r * C, C, C);
    g.clip();
    g.setTransform(1, 0, 0, 1, 0, 0);
    const n = (cols * rows * C * C * S * S) / 60;
    for (let i = 0; i < n; i++) {
      g.fillStyle = Math.random() < 0.5 ? 'rgba(255,255,255,0.05)' : 'rgba(0,0,0,0.07)';
      g.fillRect(ox + Math.random() * cols * C * S, oy + Math.random() * rows * C * S, dpr * (0.6 + Math.random()), dpr * (0.6 + Math.random()));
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
        if (!RicoArena.isActive(s, c, r)) continue;
        if (!RicoArena.isActive(s, c, r - 1)) { g.moveTo(c * C, r * C + inset); g.lineTo((c + 1) * C, r * C + inset); }
        if (!RicoArena.isActive(s, c, r + 1)) { g.moveTo(c * C, (r + 1) * C - inset); g.lineTo((c + 1) * C, (r + 1) * C - inset); }
        if (!RicoArena.isActive(s, c - 1, r)) { g.moveTo(c * C + inset, r * C); g.lineTo(c * C + inset, (r + 1) * C); }
        if (!RicoArena.isActive(s, c + 1, r)) { g.moveTo((c + 1) * C - inset, r * C); g.lineTo((c + 1) * C - inset, (r + 1) * C); }
      }
    }
    g.stroke();
    g.setLineDash([]);

    // wooden blocks: soft shadow to the lower right, a darker south face, a lit top
    const half = P.wall / 2, h = Math.max(P.wall * 0.9, px(3));
    const rects = RicoArena.walls(s).map((w) => (w.horizontal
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

  // ---- effects ---------------------------------------------------------------------------------
  const puffs = []; // { x, y, t0, life, r, color }
  const confetti = []; // { x, y, vx, vy, rot, vr, color, age, life }
  let wrecks = []; // tipped-over toys, kept for the round
  const fireAt = [-1e9, -1e9, -1e9, -1e9];
  function event(e) {
    const now = performance.now();
    if (e.type === 'roundStart') {
      puffs.length = confetti.length = 0;
      wrecks = [];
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
    }
  }

  // ---- toys ------------------------------------------------------------------------------------
  function toy(P, x, y, rad, i, squash, dark) {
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
  function roundRect(x, y, w, h, r) {
    ctx.beginPath();
    ctx.roundRect(x, y, w, h, r);
    ctx.fill();
  }

  function frame(view) {
    const now = view.now, P = view.P;
    fit(view);
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, W, H);
    ctx.drawImage(mapLayer, 0, 0);
    ctx.setTransform(S, 0, 0, S, ox, oy);
    // wrecks: the toy tipped on its side, settling with a little bounce
    for (const w of wrecks) {
      const age = now - w.t0;
      const settle = reduce ? 1 : Math.min(1, age / 380);
      const wob = reduce ? 0 : Math.sin(settle * Math.PI * 2.5) * (1 - settle) * 0.25;
      toy(P, w.x, w.y, RicoArena.angleRad(w.angle) + w.tip * (Math.PI / 2) * settle + wob, w.seat, 1, true);
      ctx.setTransform(S, 0, 0, S, ox, oy);
    }
    // ball bearings
    for (const b of RicoArena.bulletsAt(view)) {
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
    for (let i = 0; i < view.cur.players; i++) {
      const t = RicoArena.tankAt(view, i);
      if (!t.alive) continue;
      const fa = now - fireAt[i];
      const squash = reduce || fa > 140 ? 1 : 1 - 0.12 * Math.sin((fa / 140) * Math.PI);
      toy(P, t.x, t.y, t.rad, i, squash, false);
      ctx.setTransform(S, 0, 0, S, ox, oy);
    }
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
    for (let k = confetti.length - 1; k >= 0; k--) {
      const c = confetti[k];
      c.age += 16.7;
      if (c.age > c.life) { confetti.splice(k, 1); continue; }
      const slow = Math.max(0, 1 - c.age / 500);
      c.x += c.vx * P.cell * 0.012 * slow;
      c.y += c.vy * P.cell * 0.012 * slow;
      c.rot += c.vr * slow;
      ctx.save();
      ctx.translate(c.x, c.y);
      ctx.rotate(c.rot);
      ctx.globalAlpha = Math.min(1, (c.life - c.age) / 300);
      ctx.fillStyle = c.color;
      ctx.fillRect(-P.bulletR * 1.2, -P.bulletR * 0.6, P.bulletR * 2.4, P.bulletR * 1.2);
      ctx.restore();
    }
    ctx.globalAlpha = 1;
    hud(view, now);
  }

  // ---- score cards -----------------------------------------------------------------------------
  const cardsEl = $('cards'), roundEl = $('round'), clockEl = $('clock'), bannerEl = $('banner');
  let cardKey = '', bannerKey = '', last = 0;
  const WHO = { p1: '玩家 1（你）', p2: '玩家 2', bot: '电脑', idle: '不动' };
  function hud(view, now) {
    const sc = RicoArena.scores(view);
    const key = view.match.seats.join() + '|' + sc.join();
    if (key !== cardKey) {
      cardKey = key;
      cardsEl.innerHTML = view.match.seats.map((who, i) =>
        `<div class="scard" style="--c:${ENAMEL[i]}"><span class="chip">${i + 1}</span><span class="name">${WHO[who]}</span><span class="pts">${sc[i]}</span></div>`).join('');
    }
    if (now - last > 100) {
      last = now;
      roundEl.textContent = view.match.round + 1;
      clockEl.textContent = (view.cur.playTicks / 60).toFixed(1);
    }
    const b = view.banner;
    const bk = b ? `${b.kind}:${b.seconds ?? b.text}` : view.paused ? 'paused' : '';
    if (bk !== bannerKey) {
      bannerKey = bk;
      bannerEl.hidden = !bk;
      if (b && b.kind === 'countdown') bannerEl.innerHTML = `<div class="sign"><small>准备</small><span class="big">${b.seconds}</span></div>`;
      else if (b) bannerEl.innerHTML = `<div class="sign"><small>第 ${view.match.round + 1} 回合</small><span class="msg">${b.winner >= 0 ? `${b.winner + 1} 号赢了` : '平局'}</span></div>`;
      else if (view.paused) bannerEl.innerHTML = '<div class="sign"><small>暂停</small><span class="msg">按 P 继续</span></div>';
    }
  }

  if (RicoArena.touchOnly()) $('touch').hidden = false;
  await RicoArena.play({ style: 'diorama', frame, event });
})();
