// Style B, "霓虹": an arcade cabinet at night. Walls are neon tubes, tanks glowing vector
// outlines, bullets bright points with light trails; hits burst into sparks and leave a
// scorch glow for the rest of the round.
(async () => {
  'use strict';
  const $ = (id) => document.getElementById(id);
  const canvas = $('view');
  const ctx = canvas.getContext('2d');
  const reduce = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const css = getComputedStyle(document.documentElement);
  const tok = (n) => css.getPropertyValue(`--${n}`).trim();
  const SEAT = [tok('p1'), tok('p2'), tok('p3'), tok('p4')];
  const TUBE = tok('tube'), GLOW = tok('tube-glow');
  const LED = 'Silkscreen, "Microsoft YaHei", monospace';

  let W = 0, H = 0, dpr = 1, S = 1, ox = 0, oy = 0, cols = 0, rows = 0;
  let mapLayer = null, scorch = null, powerAt = 0;
  function fit(view) {
    const r = canvas.getBoundingClientRect();
    dpr = devicePixelRatio || 1;
    const w = Math.max(1, Math.round(r.width * dpr)), h = Math.max(1, Math.round(r.height * dpr));
    const s = view.cur;
    if (w !== W || h !== H || s.cols !== cols || s.rows !== rows || !mapLayer) {
      const resized = w !== W || h !== H;
      W = canvas.width = w;
      H = canvas.height = h;
      cols = s.cols;
      rows = s.rows;
      const C = view.P.cell, m = 22 * dpr;
      S = Math.min((W - 2 * m) / (cols * C), (H - 2 * m) / (rows * C));
      ox = (W - cols * C * S) / 2;
      oy = (H - rows * C * S) / 2;
      mapLayer = buildMap(view);
      if (!scorch || resized) newScorch();
    }
  }
  const px = (n) => n / S;
  function newScorch() {
    scorch = document.createElement('canvas');
    scorch.width = W;
    scorch.height = H;
  }

  function buildMap(view) {
    const s = view.cur, P = view.P, C = P.cell;
    const off = document.createElement('canvas');
    off.width = W;
    off.height = H;
    const g = off.getContext('2d');
    g.fillStyle = '#06041a';
    g.fillRect(0, 0, W, H);
    g.setTransform(S, 0, 0, S, ox, oy);
    // floor: deep violet panels with a dot at every grid corner; off-board is dark glass
    for (let r = 0; r < s.rows; r++) {
      for (let c = 0; c < s.cols; c++) {
        if (RicoArena.isActive(s, c, r)) {
          const gr = g.createLinearGradient(c * C, r * C, c * C, (r + 1) * C);
          gr.addColorStop(0, '#110b33');
          gr.addColorStop(1, '#0c0828');
          g.fillStyle = gr;
          g.fillRect(c * C, r * C, C, C);
        } else {
          const gr = g.createLinearGradient(c * C, r * C, (c + 1) * C, (r + 1) * C);
          gr.addColorStop(0, '#030212');
          gr.addColorStop(0.5, '#0a0824');
          gr.addColorStop(1, '#030212');
          g.fillStyle = gr;
          g.fillRect(c * C, r * C, C, C);
        }
      }
    }
    g.fillStyle = 'rgba(160,140,255,0.35)';
    for (let r = 0; r <= s.rows; r++) {
      for (let c = 0; c <= s.cols; c++) {
        if (RicoArena.isActive(s, c, r) || RicoArena.isActive(s, c - 1, r - 1)) g.fillRect(c * C - px(1), r * C - px(1), px(2), px(2));
      }
    }
    // neon tubes: a wide soft glow, then a narrow bright core
    const half = P.wall / 2;
    const rect = (w, k) => w.horizontal
      ? [w.x0 - half * k, w.y0 - half * k, w.x1 - w.x0 + 2 * half * k, 2 * half * k]
      : [w.x0 - half * k, w.y0 - half * k, 2 * half * k, w.y1 - w.y0 + 2 * half * k];
    const walls = RicoArena.walls(s);
    g.globalCompositeOperation = 'lighter';
    g.shadowColor = GLOW;
    g.shadowBlur = 22 * dpr;
    g.fillStyle = 'rgba(108,88,255,0.55)';
    for (const w of walls) g.fillRect(...rect(w, 1));
    g.shadowBlur = 8 * dpr;
    g.fillStyle = 'rgba(160,140,255,0.6)';
    for (const w of walls) g.fillRect(...rect(w, 0.85));
    g.shadowBlur = 0;
    g.fillStyle = TUBE;
    for (const w of walls) g.fillRect(...rect(w, 0.38));
    return off;
  }

  // ---- particles and transient effects -------------------------------------------------
  const parts = []; // { x, y, vx, vy, life, age, color, size }
  const rings = []; // { x, y, t0, color }
  const flashes = []; // { x, y, t0, color }
  const trails = new Map(); // bullet id -> [x, y, ...] recent drawn positions
  let shakeAt = -1e9;
  function burst(x, y, color, n, speed, life) {
    if (reduce) n = Math.min(n, 6);
    for (let i = 0; i < n; i++) {
      const a = Math.random() * Math.PI * 2, v = speed * (0.35 + Math.random() * 0.65);
      parts.push({ x, y, vx: Math.cos(a) * v, vy: Math.sin(a) * v, life: life * (0.6 + Math.random() * 0.4), age: 0, color, size: 1 + Math.random() * 1.6 });
    }
  }
  function event(e) {
    const now = performance.now();
    if (e.type === 'roundStart') {
      parts.length = rings.length = flashes.length = 0;
      trails.clear();
      if (scorch) scorch.getContext('2d').clearRect(0, 0, scorch.width, scorch.height);
      powerAt = now;
    } else if (e.type === 'fire') {
      flashes.push({ x: e.x, y: e.y, t0: now, color: SEAT[e.seat] });
    } else if (e.type === 'bounce') {
      burst(e.x, e.y, SEAT[e.owner], 6, 0.9, 260);
    } else if (e.type === 'destroy') {
      rings.push({ x: e.x, y: e.y, t0: now, color: SEAT[e.seat] });
      burst(e.x, e.y, SEAT[e.seat], 30, 2.4, 760);
      burst(e.x, e.y, '#ffffff', 10, 1.4, 420);
      if (!reduce) shakeAt = now;
      // a scorch that glows faintly for the rest of the round
      const g = scorch.getContext('2d');
      const sx = ox + e.x * S, sy = oy + e.y * S, rr = view0.P.halfLength * S * 2.2;
      const gr = g.createRadialGradient(sx, sy, 0, sx, sy, rr);
      gr.addColorStop(0, hexA(SEAT[e.seat], 0.38));
      gr.addColorStop(0.45, hexA(SEAT[e.seat], 0.12));
      gr.addColorStop(1, hexA(SEAT[e.seat], 0));
      g.fillStyle = gr;
      g.beginPath();
      g.arc(sx, sy, rr, 0, Math.PI * 2);
      g.fill();
    }
  }
  let view0 = { P: { halfLength: 0 } };
  const hexA = (hex, a) => {
    const n = parseInt(hex.slice(1), 16);
    return `rgba(${n >> 16},${(n >> 8) & 255},${n & 255},${a})`;
  };

  // ---- drawing ------------------------------------------------------------------------------
  function drawTank(P, t, i) {
    ctx.save();
    ctx.translate(t.x, t.y);
    ctx.rotate(t.rad);
    const hl = P.halfLength, hw = P.halfWidth;
    ctx.fillStyle = 'rgba(8,5,30,0.9)';
    ctx.fillRect(-hl, -hw, 2 * hl, 2 * hw);
    ctx.globalCompositeOperation = 'lighter';
    ctx.shadowColor = SEAT[i];
    ctx.shadowBlur = 14 * dpr;
    ctx.strokeStyle = SEAT[i];
    ctx.lineWidth = px(2);
    ctx.beginPath();
    // hull with chamfered nose
    const ch = hw * 0.35;
    ctx.moveTo(-hl, -hw); ctx.lineTo(hl - ch, -hw); ctx.lineTo(hl, -hw + ch); ctx.lineTo(hl, hw - ch); ctx.lineTo(hl - ch, hw); ctx.lineTo(-hl, hw); ctx.closePath();
    ctx.stroke();
    ctx.beginPath();
    ctx.arc(0, 0, hw * 0.5, 0, Math.PI * 2);
    ctx.stroke();
    ctx.lineWidth = px(2.6);
    ctx.beginPath();
    ctx.moveTo(hw * 0.5, 0);
    ctx.lineTo(P.reach, 0);
    ctx.stroke();
    // track lights
    ctx.shadowBlur = 0;
    ctx.fillStyle = hexA(SEAT[i], 0.55);
    for (let x = -hl * 0.75; x <= hl * 0.6; x += hl * 0.45) {
      ctx.fillRect(x, -hw * 0.86, px(2.5), px(2.5));
      ctx.fillRect(x, hw * 0.86 - px(2.5), px(2.5), px(2.5));
    }
    ctx.restore();
    // numeral above, upright
    ctx.save();
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.font = `700 ${Math.round(12 * dpr)}px ${LED}`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'bottom';
    ctx.fillStyle = SEAT[i];
    ctx.shadowColor = SEAT[i];
    ctx.shadowBlur = 8 * dpr;
    ctx.fillText(`${i + 1}P`, ox + t.x * S + shx, oy + (t.y - P.halfLength * 1.25) * S + shy);
    ctx.restore();
  }

  let shx = 0, shy = 0;
  function frame(view) {
    view0 = view;
    const now = view.now, P = view.P;
    fit(view);
    // a short shake after a hit
    const sk = now - shakeAt;
    const amp = sk < 260 ? (1 - sk / 260) * 5 * dpr : 0;
    shx = amp ? (Math.random() - 0.5) * 2 * amp : 0;
    shy = amp ? (Math.random() - 0.5) * 2 * amp : 0;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.globalCompositeOperation = 'source-over';
    ctx.fillStyle = '#06041a';
    ctx.fillRect(0, 0, W, H);
    // the tubes power on with a couple of flickers at the start of a round
    const on = now - powerAt;
    let a = 1;
    if (!reduce && on < 520) a = on < 90 ? 0.15 : on < 150 ? 0.85 : on < 210 ? 0.3 : Math.min(1, 0.4 + (on - 210) / 310);
    ctx.globalAlpha = a;
    ctx.drawImage(mapLayer, shx, shy);
    ctx.globalAlpha = 1;
    ctx.globalCompositeOperation = 'lighter';
    ctx.drawImage(scorch, shx, shy);
    ctx.globalCompositeOperation = 'source-over';
    ctx.setTransform(S, 0, 0, S, ox + shx, oy + shy);

    // bullets: trails of the last drawn positions, then the bright head
    const bullets = RicoArena.bulletsAt(view);
    const live = new Set();
    ctx.globalCompositeOperation = 'lighter';
    ctx.lineCap = 'round';
    for (const b of bullets) {
      live.add(b.id);
      let tr = trails.get(b.id);
      if (!tr) { tr = []; trails.set(b.id, tr); }
      tr.push(b.x, b.y);
      if (tr.length > 16) tr.splice(0, 2);
      for (let k = 2; k < tr.length; k += 2) {
        ctx.strokeStyle = hexA(SEAT[b.owner], (k / tr.length) * 0.7);
        ctx.lineWidth = P.bulletR * 2 * (k / tr.length);
        ctx.beginPath();
        ctx.moveTo(tr[k - 2], tr[k - 1]);
        ctx.lineTo(tr[k], tr[k + 1]);
        ctx.stroke();
      }
      ctx.shadowColor = SEAT[b.owner];
      ctx.shadowBlur = 12 * dpr;
      ctx.fillStyle = '#ffffff';
      ctx.beginPath();
      ctx.arc(b.x, b.y, P.bulletR, 0, Math.PI * 2);
      ctx.fill();
      ctx.shadowBlur = 0;
    }
    for (const id of trails.keys()) if (!live.has(id)) trails.delete(id);
    ctx.globalCompositeOperation = 'source-over';

    for (let i = 0; i < view.cur.players; i++) {
      const t = RicoArena.tankAt(view, i);
      if (t.alive) drawTank(P, t, i);
    }

    // effects in screen space
    ctx.setTransform(1, 0, 0, 1, shx, shy);
    ctx.globalCompositeOperation = 'lighter';
    for (let k = flashes.length - 1; k >= 0; k--) {
      const f = flashes[k], age = now - f.t0;
      if (age > 140) { flashes.splice(k, 1); continue; }
      const x = ox + f.x * S, y = oy + f.y * S, r = (10 + 10 * (age / 140)) * dpr;
      const gr = ctx.createRadialGradient(x, y, 0, x, y, r);
      gr.addColorStop(0, `rgba(255,255,255,${1 - age / 140})`);
      gr.addColorStop(0.4, hexA(f.color, 0.6 * (1 - age / 140)));
      gr.addColorStop(1, hexA(f.color, 0));
      ctx.fillStyle = gr;
      ctx.beginPath();
      ctx.arc(x, y, r, 0, Math.PI * 2);
      ctx.fill();
    }
    for (let k = rings.length - 1; k >= 0; k--) {
      const g = rings[k], age = now - g.t0;
      if (age > 460) { rings.splice(k, 1); continue; }
      const q = age / 460;
      ctx.strokeStyle = hexA(g.color, 1 - q);
      ctx.lineWidth = (4 - 3 * q) * dpr;
      ctx.shadowColor = g.color;
      ctx.shadowBlur = 16 * dpr;
      ctx.beginPath();
      ctx.arc(ox + g.x * S, oy + g.y * S, P.halfLength * S * (0.6 + 2.6 * q), 0, Math.PI * 2);
      ctx.stroke();
    }
    ctx.shadowBlur = 0;
    const dt = 16.7;
    for (let k = parts.length - 1; k >= 0; k--) {
      const p = parts[k];
      p.age += dt;
      if (p.age > p.life) { parts.splice(k, 1); continue; }
      p.x += p.vx * P.cell * 0.004 * (dt / 16.7);
      p.y += p.vy * P.cell * 0.004 * (dt / 16.7);
      p.vx *= 0.93;
      p.vy *= 0.93;
      const q = 1 - p.age / p.life;
      ctx.fillStyle = hexA(p.color, q);
      const x = ox + p.x * S, y = oy + p.y * S, sz = p.size * dpr * (0.6 + q);
      ctx.fillRect(x - sz, y - sz, sz * 2, sz * 2);
    }
    ctx.globalCompositeOperation = 'source-over';
    hud(view, now);
  }

  // ---- marquee scoreboard ----------------------------------------------------------------------
  const boardEl = $('board'), bannerEl = $('banner');
  let boardKey = '', bannerKey = '', lastTime = 0;
  const WHO = { p1: '玩家 1', p2: '玩家 2', bot: '电脑', idle: '不动' };
  function hud(view, now) {
    const sc = RicoArena.scores(view);
    const key = view.match.seats.join() + '|' + sc.join() + '|' + view.match.round;
    if (key !== boardKey) {
      boardKey = key;
      const cells = view.match.seats.map((who, i) =>
        `<div class="cell" style="color:${SEAT[i]}"><span class="tag">${i + 1}P · ${WHO[who]}</span><span class="num">${String(sc[i]).padStart(2, '0')}</span></div>`);
      cells.push(`<div class="cell meta"><span class="tag">回合</span><span class="num">${String(view.match.round + 1).padStart(2, '0')}</span></div>`);
      cells.push(`<div class="cell meta"><span class="tag">时间</span><span class="num" id="time">00.0</span></div>`);
      boardEl.innerHTML = cells.join('');
    }
    if (now - lastTime > 100) {
      lastTime = now;
      const t = $('time');
      if (t) t.textContent = (view.cur.playTicks / 60).toFixed(1).padStart(4, '0');
    }
    const b = view.banner;
    const bk = b ? `${b.kind}:${b.seconds ?? b.text}` : view.paused ? 'paused' : '';
    if (bk !== bannerKey) {
      bannerKey = bk;
      bannerEl.hidden = !bk;
      if (b && b.kind === 'countdown') bannerEl.innerHTML = `<div class="count">${b.seconds}</div>`;
      else if (b) {
        const color = b.winner >= 0 ? SEAT[b.winner] : TUBE;
        bannerEl.innerHTML = `<div class="result" style="color:${color}"><small>第 ${view.match.round + 1} 回合</small><strong>${b.winner >= 0 ? `${b.winner + 1}P 获胜` : '平局'}</strong></div>`;
      } else if (view.paused) bannerEl.innerHTML = `<div class="result" style="color:${TUBE}"><small>暂停</small><strong>按 P 继续</strong></div>`;
    }
  }

  if (RicoArena.touchOnly()) $('touch').hidden = false;
  await RicoArena.play({ style: 'neon', frame, event });
})();
