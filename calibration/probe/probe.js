// Black-box measurement probe. Paste into the developer console of the target's local
// two-player game page. It only dispatches synthetic key events and reads rendered canvas
// pixels; it never reads the page's scripts, variables or assets. Results are plain numbers.
// Lengths are measured in cells (the grid pitch of the current round), times in ms.
// The page must stay visible: animation frames stop while it is hidden.
(() => {
  'use strict';
  const P = {};
  const cv = () => document.querySelector('#game canvas');
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const KC = { w: 87, a: 65, s: 83, d: 68, q: 81, up: 38, down: 40, left: 37, right: 39, space: 32 };
  const KN = { w: ['w', 'KeyW'], a: ['a', 'KeyA'], s: ['s', 'KeyS'], d: ['d', 'KeyD'], q: ['q', 'KeyQ'],
    up: ['ArrowUp', 'ArrowUp'], down: ['ArrowDown', 'ArrowDown'], left: ['ArrowLeft', 'ArrowLeft'],
    right: ['ArrowRight', 'ArrowRight'], space: [' ', 'Space'] };
  // player 1 uses W/A/S/D/Q, player 2 the arrows and space
  P.keys = { 1: { f: 'w', b: 's', l: 'a', r: 'd', fire: 'q' }, 2: { f: 'up', b: 'down', l: 'left', r: 'right', fire: 'space' } };
  P.key = (type, name) => document.body.dispatchEvent(new KeyboardEvent(type, {
    key: KN[name][0], code: KN[name][1], keyCode: KC[name], which: KC[name], bubbles: true, cancelable: true }));
  P.releaseAll = () => Object.keys(KC).forEach((k) => P.key('keyup', k));

  // ---- frame access -------------------------------------------------------------------
  let full = null, fctx = null, part = null, pctx = null;
  P.grab = (scale = 1) => {
    const c = cv(), W = Math.round(c.width / scale), H = Math.round(c.height / scale);
    if (!full || full.width !== W || full.height !== H) {
      full = document.createElement('canvas'); full.width = W; full.height = H;
      fctx = full.getContext('2d', { willReadFrequently: true });
    }
    fctx.clearRect(0, 0, W, H); fctx.drawImage(c, 0, 0, W, H);
    return fctx.getImageData(0, 0, W, H);
  };
  P.crop = (sx, sy, sw, sh) => {
    if (!part || part.width !== sw || part.height !== sh) {
      part = document.createElement('canvas'); part.width = sw; part.height = sh;
      pctx = part.getContext('2d', { willReadFrequently: true });
    }
    pctx.clearRect(0, 0, sw, sh); pctx.drawImage(cv(), sx, sy, sw, sh, 0, 0, sw, sh);
    return pctx.getImageData(0, 0, sw, sh);
  };
  // read inside an animation frame, after the game has drawn it
  P.nextFrame = (scale = 1) => new Promise((res, rej) => {
    const to = setTimeout(() => rej(new Error('no animation frame: is the page visible?')), 1500);
    setTimeout(() => requestAnimationFrame(() => { clearTimeout(to); res(P.grab(scale)); }), 0);
  });

  // ---- pixel classes and blobs --------------------------------------------------------
  const isRed = (r, g, b) => r > g + 70 && r > b + 70 && g < 120;
  const isYel = (r, g, b) => r > 170 && g > 170 && b < 110;
  const isGrn = (r, g, b) => g > r + 30 && g > b + 70;
  const isWall = (d, i) => d[i + 3] > 200 && Math.abs(d[i] - d[i + 1]) < 8 && Math.abs(d[i + 1] - d[i + 2]) < 8 && d[i] >= 85 && d[i] <= 112;
  P.mask = (img, f) => { const { data: d, width: W, height: H } = img; const m = new Uint8Array(W * H);
    for (let i = 0, p = 0; i < d.length; i += 4, p++) if (d[i + 3] > 200 && f(d[i], d[i + 1], d[i + 2])) m[p] = 1; return m; };
  P.sat = (img) => P.mask(img, (r, g, b) => Math.max(r, g, b) - Math.min(r, g, b) > 70);
  P.dark = (img, th = 75) => P.mask(img, (r, g, b) => r < th && g < th && b < th);
  P.blobs = (mask, W, H, minArea = 6) => {
    const lab = new Int32Array(W * H), out = [], st = []; let id = 0;
    for (let i = 0; i < W * H; i++) {
      if (!mask[i] || lab[i]) continue; id++;
      let n = 0, sx = 0, sy = 0, x0 = 1e9, x1 = -1, y0 = 1e9, y1 = -1; st.push(i); lab[i] = id;
      while (st.length) { const p = st.pop(), x = p % W, y = (p / W) | 0; n++; sx += x; sy += y;
        if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y;
        for (const q of [p - 1, p + 1, p - W, p + W]) if (q >= 0 && q < W * H && mask[q] && !lab[q] && Math.abs((q % W) - x) <= 1) { lab[q] = id; st.push(q); } }
      if (n >= minArea) out.push({ n, cx: sx / n, cy: sy / n, x0, x1, y0, y1 });
    }
    return out;
  };

  // ---- grid ------------------------------------------------------------------------
  // wall cross-sections of 8..40 px mark grid lines; pitch = span / round(span / smallest gap)
  P.scan = async () => {
    const img = await P.nextFrame(1); const { data: d, width: W, height: H } = img;
    const wall = new Uint8Array(W * H); for (let p = 0, i = 0; p < W * H; p++, i += 4) if (isWall(d, i)) wall[p] = 1;
    const colE = new Int32Array(W + 1), rowE = new Int32Array(H + 1);
    for (let y = 0; y < H; y++) { let s = -1; for (let x = 0; x <= W; x++) { const v = x < W && wall[y * W + x];
      if (v && s < 0) s = x; else if (!v && s >= 0) { if (x - s >= 8 && x - s <= 40) colE[s]++; s = -1; } } }
    for (let x = 0; x < W; x++) { let s = -1; for (let y = 0; y <= H; y++) { const v = y < H && wall[y * W + x];
      if (v && s < 0) s = y; else if (!v && s >= 0) { if (y - s >= 8 && y - s <= 40) rowE[s]++; s = -1; } } }
    const peaks = (a) => { const o = []; for (let i = 0; i < a.length; i++) if (a[i] >= 30) { let j = i, sum = 0, w = 0;
      while (j < a.length && j < i + 4) { sum += j * a[j]; w += a[j]; j++; } o.push(sum / w); i = j; } return o; };
    const pitch = (p) => { if (p.length < 2) return null; const m = Math.min(...p.slice(1).map((v, i) => v - p[i]));
      const span = p[p.length - 1] - p[0]; return span / Math.round(span / m); };
    const xs = peaks(colE), ys = peaks(rowE), pc = pitch(xs) || pitch(ys), th = 0.08 * pc;
    P.grid = { W, H, wall, xs, ys, pitch: pc,
      box: { x0: Math.round(xs[0]), x1: Math.round(xs[xs.length - 1] + th), y0: Math.round(ys[0]), y1: Math.round(ys[ys.length - 1] + th) } };
    P.grid.cells = [Math.round((P.grid.box.x1 - P.grid.box.x0 - th) / pc), Math.round((P.grid.box.y1 - P.grid.box.y0 - th) / pc)];
    return P.grid;
  };
  // sub-pixel wall thickness from grey-level profiles across vertical and horizontal walls
  P.wallThickness = async () => {
    const img = await P.nextFrame(1), g = await P.scan(), p = g.pitch, { data: d, width: W, height: H } = img, res = [];
    const profile = (pts) => { const v = pts.map(([x, y]) => { const i = (y * W + x) * 4; return d[i + 3] > 200 ? d[i] : -1; });
      if (v.includes(-1)) return; const L = v[0], R = v[v.length - 1], core = Math.min(...v);
      if (L < 190 || R < 190 || core > 110 || core < 80) return; let t = 0;
      v.forEach((u, j) => { const fl = j < v.length / 2 ? L : R; t += Math.max(0, Math.min(1, (fl - u) / (fl - core))); });
      if (t <= 0.12 * p) res.push(t); };
    const n = Math.round(0.08 * p) + 21;
    for (const gx of g.xs) for (let y = Math.round(g.ys[0] + 0.2 * p); y < g.ys[g.ys.length - 1]; y += 7) {
      const x0 = Math.round(gx) - 10; if (x0 >= 1 && x0 + n < W) profile(Array.from({ length: n }, (_, j) => [x0 + j, y])); }
    for (const gy of g.ys) for (let x = Math.round(g.xs[0] + 0.2 * p); x < g.xs[g.xs.length - 1]; x += 7) {
      const y0 = Math.round(gy) - 10; if (y0 >= 1 && y0 + n < H) profile(Array.from({ length: n }, (_, j) => [x, y0 + j])); }
    res.sort((a, b) => a - b); const med = res[res.length >> 1];
    return { pitch: p, profiles: res.length, thicknessCells: med / p };
  };
  P.ray = (x, y, deg) => { const g = P.grid, a = deg * Math.PI / 180, dx = Math.cos(a), dy = Math.sin(a);
    for (let s = 0; s < 1600; s += 0.5) { const X = Math.round(x + dx * s), Y = Math.round(y + dy * s);
      if (X < 0 || Y < 0 || X >= g.W || Y >= g.H) return null; if (g.wall[Y * g.W + X]) return s; } return null; };

  // ---- tanks ------------------------------------------------------------------------
  // player 1: yellow and green hull, red turret; player 2: red hull, green turret
  const MID = 0.0149;   // the mean of hull and turret centroids sits this many cells ahead of the pivot
  P.measure = (img, kind) => { const { data: d, width: W, height: H } = img; let nb = 0, bx = 0, by = 0, nt = 0, tx = 0, ty = 0;
    for (let y = 0, i = 0; y < H; y++) for (let x = 0; x < W; x++, i += 4) { if (d[i + 3] < 200) continue;
      const r = d[i], g = d[i + 1], b = d[i + 2], red = isRed(r, g, b), gy = isYel(r, g, b) || isGrn(r, g, b);
      if (kind === 1 ? red : gy) { nt++; tx += x; ty += y; } else if (kind === 1 ? gy : red) { nb++; bx += x; by += y; } }
    if (!nb || !nt) return null; bx /= nb; by /= nb; tx /= nt; ty /= nt;
    return { bx, by, tx, ty, nb, nt, ang: Math.atan2(ty - by, tx - bx) * 180 / Math.PI }; };
  P.pose = (m, sx, sy) => { const a = m.ang * Math.PI / 180, k = MID * P.grid.pitch;
    return { x: sx + (m.bx + m.tx) / 2 - k * Math.cos(a), y: sy + (m.by + m.ty) / 2 - k * Math.sin(a), ang: m.ang }; };
  P.findTanks = async () => {
    const g = P.grid || await P.scan(), img = await P.nextFrame(2), W = img.width, H = img.height;
    const groups = [];
    for (const c of P.blobs(P.sat(img), W, H, 60)) { if (c.x0 < 4 && c.y0 < 4) continue;
      const o = groups.find((q) => Math.hypot(q.cx - c.cx, q.cy - c.cy) < 45);
      if (o) { const n = o.n + c.n; o.cx = (o.cx * o.n + c.cx * c.n) / n; o.cy = (o.cy * o.n + c.cy * c.n) / n; o.n = n; }
      else groups.push({ cx: c.cx, cy: c.cy, n: c.n }); }
    const R = Math.round(0.71 * g.pitch), out = {};
    for (const q of groups) { const x = q.cx * 2, y = q.cy * 2; if (q.n * 4 < g.pitch * g.pitch * 0.05) continue;
      if (x < g.box.x0 - 5 || x > g.box.x1 + 5 || y < g.box.y0 - 5 || y > g.box.y1 + 5) continue;
      const sx = Math.max(0, Math.round(x - R)), sy = Math.max(0, Math.round(y - R)), im = P.crop(sx, sy, 2 * R, 2 * R);
      let yel = 0; for (let i = 0; i < im.data.length; i += 4) if (im.data[i + 3] > 200 && isYel(im.data[i], im.data[i + 1], im.data[i + 2])) yel++;
      const kind = yel > g.pitch * g.pitch * 0.004 ? 1 : 2, m = P.measure(im, kind);
      if (m && !out[kind]) out[kind] = P.pose(m, sx, sy); }
    return out;
  };
  // track one tank while replaying scripted key events [[ms, 'keydown'|'keyup', key], ...]
  P.track = (kind, start, durMs, events = []) => new Promise((res) => {
    const R = Math.round(0.71 * P.grid.pitch); let p = { x: start.x, y: start.y }, ei = 0, last = null, unw = 0, done = false;
    const log = [], t0 = performance.now();
    const fin = () => { if (done) return; done = true; for (; ei < events.length; ei++) P.key(events[ei][1], events[ei][2]); res({ log, events }); };
    const guard = setTimeout(fin, durMs + 1500);
    const f = () => { if (done) return; const now = performance.now() - t0;
      while (ei < events.length && events[ei][0] <= now) { P.key(events[ei][1], events[ei][2]); events[ei].push(now); ei++; }
      const sx = Math.max(0, Math.round(p.x - R)), sy = Math.max(0, Math.round(p.y - R)), m = P.measure(P.crop(sx, sy, 2 * R, 2 * R), kind);
      if (m) { const q = P.pose(m, sx, sy); p = q; if (last !== null) { let da = m.ang - last; da -= 360 * Math.round(da / 360); unw += da; } else unw = m.ang;
        last = m.ang; log.push([now, q.x, q.y, unw]); }
      if (now < durMs) requestAnimationFrame(f); else { clearTimeout(guard); fin(); } };
    setTimeout(() => requestAnimationFrame(f), 0);
  });
  P.fit = (rows, t0, t1) => { const s = rows.filter((a) => a[0] >= t0 && a[0] <= t1), n = s.length; if (n < 5) return null;
    const mt = s.reduce((u, a) => u + a[0], 0) / n, mx = s.reduce((u, a) => u + a[1], 0) / n, my = s.reduce((u, a) => u + a[2], 0) / n;
    let tt = 0, tx = 0, ty = 0; for (const a of s) { const dt = a[0] - mt; tt += dt * dt; tx += dt * (a[1] - mx); ty += dt * (a[2] - my); }
    const vx = tx / tt * 1000, vy = ty / tt * 1000; return { n, v: Math.hypot(vx, vy), vx, vy, mt, mx, my }; };
  P.turnTo = async (kind, target) => { const K = P.keys[kind];
    for (let tries = 0; tries < 6; tries++) { const t = (await P.findTanks())[kind]; if (!t) return null;
      let e = target - t.ang; e -= 360 * Math.round(e / 360); if (Math.abs(e) < 1.2) return t;
      const key = e > 0 ? K.r : K.l, ms = Math.max(8, Math.abs(e) / 0.2865 - 14);
      P.key('keydown', key); await sleep(ms); P.key('keyup', key); await sleep(150); }
    return (await P.findTanks())[kind]; };

  // ---- experiments -----------------------------------------------------------------
  // forward then reverse along the current heading; speeds in cells/s
  P.speedTrial = async (kind, fwdMs = 500, backMs = 620) => { const K = P.keys[kind], t = (await P.findTanks())[kind];
    const ev = [[120, 'keydown', K.f], [120 + fwdMs, 'keyup', K.f], [340 + fwdMs, 'keydown', K.b], [340 + fwdMs + backMs, 'keyup', K.b]];
    const r = await P.track(kind, t, 560 + fwdMs + backMs, ev), at = (i) => ev[i][3];
    const F = P.fit(r.log, at(0) + 70, at(1) - 5), B = P.fit(r.log, at(2) + 70, at(3) - 5), pc = P.grid.pitch;
    return { forward: F && F.v / pc, reverse: B && B.v / pc, pitch: pc }; };
  // hold a turn key; rate in rad/s
  P.turnTrial = async (kind, side = 'l', ms = 1400) => { const K = P.keys[kind][side], t = (await P.findTanks())[kind];
    const r = await P.track(kind, t, ms + 300, [[150, 'keydown', K], [150 + ms, 'keyup', K]]);
    const s = r.log.filter((a) => a[0] > r.events[0][3] + 60 && a[0] < r.events[1][3] - 10), a0 = s[0], a1 = s[s.length - 1];
    return Math.abs(a1[3] - a0[3]) / ((a1[0] - a0[0]) / 1000) * Math.PI / 180; };
  // moving dark blobs of bullet size inside the map, every frame for durMs; presses at the given times
  P.watchBullets = (kind, durMs, pressAt = [100]) => new Promise((res) => {
    const g = P.grid, b = g.box, w = b.x1 - b.x0 + 1, h = b.y1 - b.y0 + 1, ea = Math.PI * (0.0397 * g.pitch) ** 2, K = P.keys[kind];
    const log = [], presses = [], t0 = performance.now(); let done = false;
    pressAt.forEach((at) => setTimeout(() => { presses.push(performance.now() - t0); P.key('keydown', K.fire); setTimeout(() => P.key('keyup', K.fire), 20); }, at));
    const fin = () => { if (!done) { done = true; res({ log, presses }); } }, guard = setTimeout(fin, durMs + 2000);
    const f = () => { if (done) return; const now = performance.now() - t0, im = P.crop(b.x0, b.y0, w, h);
      log.push([now, P.blobs(P.dark(im), w, h, 8).filter((c) => c.n >= ea * 0.5 && c.n <= ea * 1.6 && c.x1 - c.x0 < 0.14 * g.pitch && c.y1 - c.y0 < 0.14 * g.pitch)
        .map((c) => [c.cx + b.x0, c.cy + b.y0, c.n])]);
      if (now < durMs) requestAnimationFrame(f); else { clearTimeout(guard); fin(); } };
    setTimeout(() => requestAnimationFrame(f), 0);
  });
  // link blobs into tracks by constant-velocity prediction; static blobs are dropped
  P.tracks = (log) => { const pc = P.grid.pitch, key = (q) => Math.round(q[0] / 3) + ',' + Math.round(q[1] / 3), freq = new Map();
    for (const [, bs] of log) for (const q of bs) freq.set(key(q), (freq.get(key(q)) || 0) + 1);
    const stat = new Set([...freq].filter(([, v]) => v > Math.max(25, log.length * 0.15)).map(([k]) => k)), tr = [];
    for (const [t, bs] of log) { const cand = bs.filter((q) => !stat.has(key(q))), used = new Set();
      for (const s of tr) { if (s.dead) continue; const l = s.pts[s.pts.length - 1], dt = t - l[0]; if (dt > 150) { s.dead = true; continue; }
        const pv = s.pts.length > 1 ? s.pts[s.pts.length - 2] : null;
        const px = pv ? l[1] + (l[1] - pv[1]) / ((l[0] - pv[0]) || 1) * dt : l[1], py = pv ? l[2] + (l[2] - pv[2]) / ((l[0] - pv[0]) || 1) * dt : l[2];
        let best = -1, bd = 1e9; cand.forEach((q, i) => { if (used.has(i)) return; const dd = Math.hypot(q[0] - px, q[1] - py); if (dd < bd) { bd = dd; best = i; } });
        if (best >= 0 && bd <= Math.max(0.06 * pc, dt * 0.003 * pc)) { used.add(best); s.pts.push([t, cand[best][0], cand[best][1]]); } }
      cand.forEach((q, i) => { if (!used.has(i)) tr.push({ pts: [[t, q[0], q[1]]] }); }); }
    return tr.filter((s) => s.pts.length >= 8).map((s) => s.pts); };
  // one shot; bullet speed per straight segment (cells/s) and time from key press to last sighting (s)
  P.bulletTrial = async (kind, watchMs = 10700) => { await P.scan(); const t = (await P.findTanks())[kind];
    const r = await P.watchBullets(kind, watchMs, [100]), pc = P.grid.pitch;
    const mine = P.tracks(r.log).filter((s) => Math.hypot(s[0][1] - t.x, s[0][2] - t.y) < 0.5 * pc && s[0][0] >= r.presses[0] - 2 && s[0][0] < r.presses[0] + 40);
    if (!mine.length) return null; const s = mine[0], segs = [];
    let a = 0; for (let i = 6; i < s.length - 6; i++) { const d1 = Math.atan2(s[i][2] - s[i - 6][2], s[i][1] - s[i - 6][1]), d2 = Math.atan2(s[i + 6][2] - s[i][2], s[i + 6][1] - s[i][1]);
      let dd = d2 - d1; dd -= 2 * Math.PI * Math.round(dd / (2 * Math.PI)); if (Math.abs(dd) > 0.2) { if (i - 6 - a >= 6) segs.push(P.fit(s.slice(a, i - 5), -1e9, 1e9)); a = i + 6; i += 6; } }
    if (s.length - a >= 6) segs.push(P.fit(s.slice(a), -1e9, 1e9));
    return { speeds: segs.filter(Boolean).map((f) => f.v / pc), lastSeenS: (s[s.length - 1][0] - r.presses[0]) / 1000, pitch: pc }; };

  window.probe = P;
})();
