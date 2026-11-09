// Weapon and power-up measurement helpers. Paste into the target page after probe.js.
// Same rules as probe.js: synthetic key events in, rendered canvas pixels out, nothing else.
// The game draws with WebGL, so every pixel read happens inside an animation frame.
(() => {
  'use strict';
  const P = window.probe, W = window.wpn || {};
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const frame = () => new Promise((r) => requestAnimationFrame(() => r(performance.now())));
  const th = () => 0.08 * P.grid.pitch;

  // ---- maze ---------------------------------------------------------------------------
  W.center = (i, j) => { const g = P.grid; return [g.box.x0 + th() / 2 + (i + 0.5) * g.pitch, g.box.y0 + th() / 2 + (j + 0.5) * g.pitch]; };
  W.cellOf = (x, y) => { const g = P.grid; return [Math.floor((x - g.box.x0 - th() / 2) / g.pitch), Math.floor((y - g.box.y0 - th() / 2) / g.pitch)]; };
  // a passage is open unless most points along the shared edge have wall pixels across it
  // (tanks and crates have grey outlines too, so the line between the centres is not enough)
  W.open = (a, b) => { const g = P.grid, p = g.pitch, [x0, y0] = W.center(...a), [x1, y1] = W.center(...b);
    const mx = (x0 + x1) / 2, my = (y0 + y1) / 2, ux = (y1 - y0) / p, uy = (x1 - x0) / p; let walled = 0, n = 0;
    for (let s = -0.3; s <= 0.3001; s += 0.05) { n++; let hit = false;
      for (let t = -0.08 * p; t <= 0.08 * p && !hit; t += 1) { const x = Math.round(mx + ux * s * p + uy * t), y = Math.round(my + uy * s * p + ux * t);
        if (g.wall[y * g.W + x]) hit = true; }
      if (hit) walled++; }
    return walled * 2 < n; };
  // breadth-first over open passages; cells in `avoid` (e.g. other crates) are not entered
  W.path = (from, to, avoid = []) => { const [nx, ny] = P.grid.cells, key = (c) => c[0] + ',' + c[1], prev = new Map([[key(from), null]]), q = [from];
    const no = new Set(avoid.map(key));
    while (q.length) { const c = q.shift(); if (c[0] === to[0] && c[1] === to[1]) break;
      for (const [dx, dy] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) { const d = [c[0] + dx, c[1] + dy];
        if (d[0] < 0 || d[1] < 0 || d[0] >= nx || d[1] >= ny || prev.has(key(d)) || no.has(key(d)) || !W.open(c, d)) continue; prev.set(key(d), c); q.push(d); } }
    if (!prev.has(key(to))) return null; const out = []; for (let c = to; c; c = prev.get(key(c))) out.unshift(c); return out; };

  // ---- driving --------------------------------------------------------------------------
  // turn to face the point, then drive the measured distance; repeat until within tol cells
  W.goTo = async (kind, x, y, tol = 0.08) => { const K = P.keys[kind];
    for (let step = 0; step < 8; step++) { const t = (await P.findTanks())[kind]; if (!t) return null;
      const d = Math.hypot(x - t.x, y - t.y) / P.grid.pitch; if (d < tol) return t;
      await P.turnTo(kind, Math.atan2(y - t.y, x - t.x) * 180 / Math.PI);
      P.key('keydown', K.f); await sleep(Math.max(20, d / 1.6 * 1000 - 25)); P.key('keyup', K.f); await sleep(120); }
    return (await P.findTanks())[kind]; };
  W.drive = async (kind, cell, avoid = []) => { await P.scan(); const t = (await P.findTanks())[kind]; if (!t) return 'no tank';
    const p = W.path(W.cellOf(t.x, t.y), cell, avoid); if (!p) return 'no path';
    for (const c of p.slice(1)) { const r = await W.goTo(kind, ...W.center(...c), 0.12); if (!r) return 'lost tank'; }
    return W.goTo(kind, ...W.center(...cell), 0.05); };

  // ---- crates -------------------------------------------------------------------------
  // a cell holds a crate when its centre square differs from the floor sampled near the corners
  W.crates = async () => { await frame(); const g = P.grid, out = [], R = Math.round(0.16 * g.pitch);
    for (let i = 0; i < g.cells[0]; i++) for (let j = 0; j < g.cells[1]; j++) { const [cx, cy] = W.center(i, j);
      const fl = P.crop(Math.round(cx - 0.36 * g.pitch), Math.round(cy - 0.36 * g.pitch), 4, 4).data;
      const im = P.crop(Math.round(cx - R), Math.round(cy - R), 2 * R, 2 * R).data; let diff = 0, sat = 0;
      for (let k = 0; k < im.length; k += 4) { const e = Math.abs(im[k] - fl[0]) + Math.abs(im[k + 1] - fl[1]) + Math.abs(im[k + 2] - fl[2]);
        if (e > 40) diff++; if (Math.max(im[k], im[k + 1], im[k + 2]) - Math.min(im[k], im[k + 1], im[k + 2]) > 60) sat++; }
      const f = diff / (im.length / 4), fs = sat / (im.length / 4); if (f > 0.25 && fs < 0.25) out.push({ cell: [i, j], fill: +f.toFixed(2), sat: +fs.toFixed(2) }); }
    return out; };

  // rotation-invariant icon signature: dark-pixel share in four rings around the crate centre
  W.sig = async (cell) => { await frame(); const g = P.grid, [cx, cy] = W.center(...cell), R = Math.round(0.2 * g.pitch);
    const im = P.crop(Math.round(cx - R), Math.round(cy - R), 2 * R, 2 * R), d = im.data, ring = [0, 0, 0, 0], all = [0, 0, 0, 0];
    for (let y = 0; y < 2 * R; y++) for (let x = 0; x < 2 * R; x++) { const r = Math.hypot(x - R, y - R) / R; if (r >= 1) continue;
      const b = Math.min(3, Math.floor(r * 4)), i = (y * 2 * R + x) * 4; all[b]++; if ((d[i] + d[i + 1] + d[i + 2]) / 3 < 90) ring[b]++; }
    let ns = 0, sr = 0, sg = 0, sb = 0; for (let i = 0; i < d.length; i += 4) if (Math.max(d[i], d[i + 1], d[i + 2]) - Math.min(d[i], d[i + 1], d[i + 2]) > 60) { ns++; sr += d[i]; sg += d[i + 1]; sb += d[i + 2]; }
    return ring.map((v, i) => +(v / all[i]).toFixed(3)).concat([+(ns / (d.length / 4)).toFixed(3), ns ? [sr, sg, sb].map((v) => Math.round(v / ns)).join('/') : '']); };

  // ---- generic recorder -------------------------------------------------------------------
  // every frame: pixels that differ from a reference frame, grouped into blobs with mean colour
  W.diffBlobs = (img, ref, minArea) => { const { data: d, width: Wd, height: H } = img, r = ref.data, m = new Uint8Array(Wd * H);
    for (let p = 0, i = 0; p < Wd * H; p++, i += 4) if (Math.abs(d[i] - r[i]) + Math.abs(d[i + 1] - r[i + 1]) + Math.abs(d[i + 2] - r[i + 2]) > 70) m[p] = 1;
    const lab = new Int32Array(Wd * H), out = [], st = []; let id = 0;
    for (let s = 0; s < Wd * H; s++) { if (!m[s] || lab[s]) continue; id++;
      let n = 0, sx = 0, sy = 0, x0 = 1e9, x1 = -1, y0 = 1e9, y1 = -1, cr = 0, cg = 0, cb = 0; st.push(s); lab[s] = id;
      while (st.length) { const p = st.pop(), x = p % Wd, y = (p / Wd) | 0, i = p * 4; n++; sx += x; sy += y; cr += d[i]; cg += d[i + 1]; cb += d[i + 2];
        if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y;
        for (const q of [p - 1, p + 1, p - Wd, p + Wd]) if (q >= 0 && q < Wd * H && m[q] && !lab[q] && Math.abs((q % Wd) - x) <= 1) { lab[q] = id; st.push(q); } }
      if (n >= minArea) out.push([sx / n, sy / n, n, x0, x1, y0, y1, Math.round(cr / n), Math.round(cg / n), Math.round(cb / n)]); }
    return out; };
  // events: [[ms, 'keydown'|'keyup', key]]; frames: [t, blobs in full canvas pixels]
  W.record = (durMs, events = [], { scale = 2, minArea = 2, ref = null } = {}) => new Promise((res) => {
    const log = [], t0 = performance.now(); let ei = 0, done = false, base = ref;
    const fin = () => { if (done) return; done = true; for (; ei < events.length; ei++) P.key(events[ei][1], events[ei][2]); W.last = { log, events }; res(W.last); };
    const guard = setTimeout(fin, durMs + 2000);
    const f = () => { if (done) return; const now = performance.now() - t0;
      while (ei < events.length && events[ei][0] <= now) { P.key(events[ei][1], events[ei][2]); events[ei].push(now); ei++; }
      const img = P.grab(scale);
      if (!base) base = new ImageData(new Uint8ClampedArray(img.data), img.width, img.height);
      else log.push([now, W.diffBlobs(img, base, minArea).map((b) => [b[0] * scale, b[1] * scale, b[2] * scale * scale, b[3] * scale, b[4] * scale, b[5] * scale, b[6] * scale, b[7], b[8], b[9]])]);
      if (now < durMs) requestAnimationFrame(f); else { clearTimeout(guard); fin(); } };
    requestAnimationFrame(f);
  });
  // link small blobs into tracks by nearest neighbour with constant-velocity prediction
  W.tracks = (log, { maxArea = 1e9, minArea = 0, gate = 0.12, minLen = 4, skip } = {}) => { const pc = P.grid.pitch, tr = [];
    for (const [t, bs] of log) { const cand = bs.filter((b) => b[2] >= minArea && b[2] <= maxArea && !(skip && skip(b))), used = new Set();
      for (const s of tr) { if (s.dead) continue; const l = s.pts[s.pts.length - 1], dt = t - l[0]; if (dt > 120) { s.dead = true; continue; }
        const pv = s.pts.length > 1 ? s.pts[s.pts.length - 2] : null, vx = pv ? (l[1] - pv[1]) / ((l[0] - pv[0]) || 1) : 0, vy = pv ? (l[2] - pv[2]) / ((l[0] - pv[0]) || 1) : 0;
        const px = l[1] + vx * dt, py = l[2] + vy * dt; let best = -1, bd = 1e9;
        cand.forEach((q, i) => { if (used.has(i)) return; const dd = Math.hypot(q[0] - px, q[1] - py); if (dd < bd) { bd = dd; best = i; } });
        if (best >= 0 && bd <= gate * pc + (pv ? 0 : 0.06 * pc * dt / 6)) { used.add(best); const q = cand[best]; s.pts.push([t, q[0], q[1], q[2]]); } }
      cand.forEach((q, i) => { if (!used.has(i)) tr.push({ pts: [[t, q[0], q[1], q[2]]], col: [q[7], q[8], q[9]] }); }); }
    return tr.filter((s) => s.pts.length >= minLen); };
  // straight segments of a track split at direction changes; speed in cells/s
  W.segments = (pts, turn = 0.25, pc = P.grid.pitch) => { const segs = []; let a = 0;
    for (let i = 3; i < pts.length - 3; i++) { const d1 = Math.atan2(pts[i][2] - pts[i - 3][2], pts[i][1] - pts[i - 3][1]), d2 = Math.atan2(pts[i + 3][2] - pts[i][2], pts[i + 3][1] - pts[i][1]);
      let dd = d2 - d1; dd -= 2 * Math.PI * Math.round(dd / (2 * Math.PI));
      if (Math.abs(dd) > turn) { if (i - 2 - a >= 4) segs.push(P.fit(pts.slice(a, i - 1), -1e9, 1e9)); a = i + 3; i += 3; } }
    if (pts.length - a >= 4) segs.push(P.fit(pts.slice(a), -1e9, 1e9));
    return segs.filter(Boolean).map((f) => ({ v: +(f.v / pc).toFixed(4), n: f.n, dir: +(Math.atan2(f.vy, f.vx) * 180 / Math.PI).toFixed(1) })); };
  W.summary = (tr, t0 = 0) => tr.map((s) => { const a = s.pts[0], b = s.pts[s.pts.length - 1], pc = P.grid.pitch;
    return { t0: +(a[0] - t0).toFixed(1), t1: +(b[0] - t0).toFixed(1), n: s.pts.length, area: Math.round(s.pts.reduce((u, p) => u + p[3], 0) / s.pts.length),
      from: [+(a[1] / pc).toFixed(3), +(a[2] / pc).toFixed(3)], to: [+(b[1] / pc).toFixed(3), +(b[2] / pc).toFixed(3)], col: s.col, segs: W.segments(s.pts) }; });

  // dark blobs only (bullets, pellets, shrapnel): unaffected by the screen shake of explosions
  W.recordDark = (durMs, events = [], { th = 80, a0 = 0.0008, a1 = 0.02 } = {}) => new Promise((res) => {
    const g = P.grid, b = g.box, w = b.x1 - b.x0 + 1, h = b.y1 - b.y0 + 1, pc2 = g.pitch * g.pitch, log = [], t0 = performance.now(); let ei = 0, done = false;
    const fin = () => { if (done) return; done = true; for (; ei < events.length; ei++) P.key(events[ei][1], events[ei][2]); W.last = { log, events }; res(W.last); };
    const guard = setTimeout(fin, durMs + 2000);
    const f = () => { if (done) return; const now = performance.now() - t0;
      while (ei < events.length && events[ei][0] <= now) { P.key(events[ei][1], events[ei][2]); events[ei].push(now); ei++; }
      const im = P.crop(b.x0, b.y0, w, h);
      log.push([now, P.blobs(P.dark(im, th), w, h, 3).filter((c) => c.n >= a0 * pc2 && c.n <= a1 * pc2)
        .map((c) => [c.cx + b.x0, c.cy + b.y0, c.n, c.x0 + b.x0, c.x1 + b.x0, c.y0 + b.y0, c.y1 + b.y0, 0, 0, 0])]);
      if (now < durMs) requestAnimationFrame(f); else { clearTimeout(guard); fin(); } };
    requestAnimationFrame(f);
  });

  // ---- round control ----------------------------------------------------------------------
  // both recorders in one frame loop: diff blobs at half resolution, dark blobs at full resolution
  W.recordBoth = (durMs, events = [], { th = 80, a0 = 0.0008, a1 = 0.02, scale = 2 } = {}) => new Promise((res) => {
    const g = P.grid, b = g.box, w = b.x1 - b.x0 + 1, h = b.y1 - b.y0 + 1, pc2 = g.pitch * g.pitch, diff = [], dark = [], t0 = performance.now();
    let ei = 0, done = false, base = null;
    const fin = () => { if (done) return; done = true; for (; ei < events.length; ei++) P.key(events[ei][1], events[ei][2]); res({ diff, dark, events }); };
    const guard = setTimeout(fin, durMs + 2000);
    const f = () => { if (done) return; const now = performance.now() - t0;
      while (ei < events.length && events[ei][0] <= now) { P.key(events[ei][1], events[ei][2]); events[ei].push(now); ei++; }
      const img = P.grab(scale);
      if (!base) base = new ImageData(new Uint8ClampedArray(img.data), img.width, img.height);
      else diff.push([now, W.diffBlobs(img, base, 2).map((q) => [q[0] * scale, q[1] * scale, q[2] * scale * scale, q[3] * scale, q[4] * scale, q[5] * scale, q[6] * scale, q[7], q[8], q[9]])]);
      const im = P.crop(b.x0, b.y0, w, h);
      dark.push([now, P.blobs(P.dark(im, th), w, h, 3).filter((c) => c.n >= a0 * pc2 && c.n <= a1 * pc2)
        .map((c) => [c.cx + b.x0, c.cy + b.y0, c.n, c.x0 + b.x0, c.x1 + b.x0, c.y0 + b.y0, c.y1 + b.y0, 0, 0, 0])]);
      if (now < durMs) requestAnimationFrame(f); else { clearTimeout(guard); fin(); } };
    requestAnimationFrame(f);
  });
  // one experiment: wait for a crate, fetch it with `kind`, aim along the longest free off-axis ray, fire
  // presses: list of [atMs, holdMs]; the raw logs are kept in W.trials for later analysis
  W.trials = W.trials || [];
  W.trial = async ({ kind = 2, presses = [[300, 40]], durMs = 9000, want = null, waitMs = 60000, scale = 2 } = {}) => {
    const S = W.watching; if (S) S.pause = true; const rec = { at: Math.round(performance.now()) };
    try {
      await P.scan(); rec.map = await W.mapKey(); const t0 = performance.now(); let cr = [];
      while (performance.now() - t0 < waitMs) { cr = await W.crates(); if (cr.length) break; await sleep(500); }
      if (!cr.length) return (rec.err = 'no crate', rec);
      const tk = await P.findTanks(); if (!tk[kind]) return (rec.err = 'no tank', rec);
      const other = tk[3 - kind] ? [W.cellOf(tk[3 - kind].x, tk[3 - kind].y)] : [], from = W.cellOf(tk[kind].x, tk[kind].y);
      let best = null;
      for (const c of cr) { const sig = await W.sig(c.cell); if (want && !want(sig)) continue;
        const p = W.path(from, c.cell, cr.filter((d) => d !== c).map((d) => d.cell).concat(other)); if (p && (!best || p.length < best.p.length)) best = { c, p, sig }; }
      if (!best) return (rec.err = 'no reachable crate', rec);
      rec.cell = best.c.cell; rec.sig = best.sig; rec.path = best.p;
      const avoid = cr.filter((d) => d !== best.c).map((d) => d.cell).concat(other);
      const r = await W.drive(kind, best.c.cell, avoid); if (!r || typeof r === 'string') return (rec.err = 'drive: ' + r, rec);
      rec.picked = !(await W.crates()).some((d) => d.cell.join() === best.c.cell.join());
      const me = (await P.findTanks())[kind]; let aim = null;
      for (const a of [20, 70, 110, 160, 200, 250, 290, 340]) { const d = P.ray(me.x, me.y, a); if (d && (!aim || d > aim.d)) aim = { a, d }; }
      rec.aim = await P.turnTo(kind, aim.a); rec.pitch = P.grid.pitch; rec.box = P.grid.box;
      const fire = P.keys[kind].fire, ev = []; for (const [at, hold] of presses) { ev.push([at, 'keydown', fire]); ev.push([at + hold, 'keyup', fire]); }
      const out = await W.recordBoth(durMs, ev, { scale }); rec.events = out.events; rec.diff = out.diff; rec.dark = out.dark;
      rec.mapAfter = await W.mapKey(); return rec;
    } finally { P.releaseAll(); W.trials.push(rec); if (S) S.pause = false; } };
  // the shot's tracks relative to the shooter: forward and lateral offset of the first point, speeds
  W.shots = (rec, { from = 'dark', gate = 0.2, minLen = 6, maxArea = 1e9 } = {}) => { const pc = rec.pitch, a = rec.aim.ang * Math.PI / 180, p0 = rec.events[0][3];
    return W.tracks(rec[from], { gate, minLen, maxArea }).filter((s) => s.pts[0][0] > p0 - 20).map((s) => { const q = s.pts[0], z = s.pts[s.pts.length - 1], dx = (q[1] - rec.aim.x) / pc, dy = (q[2] - rec.aim.y) / pc;
      return { t0: Math.round(q[0] - p0), t1: Math.round(z[0] - p0), n: s.pts.length, area: Math.round(s.pts.reduce((u, p) => u + p[3], 0) / s.pts.length / pc / pc * 1e4) / 1e4,
        fwd: +(dx * Math.cos(a) + dy * Math.sin(a)).toFixed(3), lat: +(-dx * Math.sin(a) + dy * Math.cos(a)).toFixed(3), col: s.col, segs: W.segments(s.pts, 0.25, pc) }; }); };

  // end the round: fire straight at the nearest wall, the bullet comes straight back
  W.selfKill = async (kind) => { await P.scan(); const t = (await P.findTanks())[kind]; if (!t) return 'no tank';
    let best = null; for (const a of [0, 90, 180, -90]) { const d = P.ray(t.x, t.y, a); if (d && d > 0.33 * P.grid.pitch && (!best || d < best.d)) best = { a, d }; }
    if (!best) return 'no wall'; await P.turnTo(kind, best.a); P.key('keydown', P.keys[kind].fire); await sleep(40); P.key('keyup', P.keys[kind].fire);
    return best; };

  // background log of map changes and crate appearances, polled every 250 ms
  W.watch = () => { if (W.watching) return W.watching; const S = W.watching = { on: true, log: [] }; let key = null, seen = new Map();
    (async () => { while (S.on) { await sleep(250); if (S.pause) continue; try {
      const k = await W.mapKey(); const now = performance.now();
      if (k !== key) { key = k; seen = new Map(); S.log.push(['map', Math.round(now), k]); continue; }
      const cr = await W.crates(), ks = new Map(cr.map((c) => [c.cell.join(','), c]));
      for (const [c] of ks) if (!seen.has(c)) { seen.set(c, now); S.log.push(['+', Math.round(now), c, await W.sig(ks.get(c).cell)]); }
      for (const [c] of seen) if (!ks.has(c)) { seen.delete(c); S.log.push(['-', Math.round(now), c]); }
    } catch (e) { S.log.push(['err', Math.round(performance.now()), String(e)]); } } })();
    return S; };
  // the round restarts on a new map; the key includes every passage, so same-size maps differ
  W.mapKey = async () => { const g = await P.scan(); let s = ''; const [nx, ny] = g.cells;
    for (let j = 0; j < ny; j++) for (let i = 0; i < nx; i++) s += (i + 1 < nx && W.open([i, j], [i + 1, j]) ? 1 : 0) + '' + (j + 1 < ny && W.open([i, j], [i, j + 1]) ? 1 : 0);
    return [g.pitch, g.cells.join('x'), s].join('/'); };
  // run n trials back to back; after each, end the round unless it already ended, and wait for the next map
  W.loop = async (n, opts = {}) => { const L = W.loopState = { i: 0, log: [], stop: false };
    for (let i = 0; i < n && !L.stop; i++) { L.i = i;
      let rec = await W.trial({ ...opts, kind: 2 }); rec.kind = 2;
      if (rec.err && /reachable|no tank|drive/.test(rec.err)) { rec = await W.trial({ ...opts, kind: 1, waitMs: 1000 }); rec.kind = 1; }
      L.log.push([i, rec.err || 'ok', rec.kind, rec.cell, rec.sig && rec.sig.slice(0, 4), rec.picked]);
      const key = await W.mapKey(); let nm = await W.waitNewMap(key, 6000);
      if (!nm) { const tk = await P.findTanks(); await W.selfKill(tk[1] ? 1 : 2); nm = await W.waitNewMap(key, 15000); }
      if (!nm) { L.log.push([i, 'round did not end']); break; }
      await sleep(3000); }
    L.done = true; return L; };
  W.waitNewMap = async (old, maxMs = 30000) => { const t0 = performance.now();
    while (performance.now() - t0 < maxMs) { await sleep(150); const k = await W.mapKey(); if (k !== old) return { key: k, at: performance.now() }; }
    return null; };

  window.wpn = W;
})();
