// Shared harness for the G3 style prototypes: runs the real kernel (WASM) at 60 tick/s,
// reads player input and the built-in bot, plays rounds of a match, and hands every
// animation frame two consecutive snapshots plus an interpolation factor to a style's
// renderer. A style draws; it never changes the rules. WASM_B64 is injected by
// scripts/build-style-pages.mjs.
//
//   const game = await RicoArena.run({ mode: 'duel', seats: ['p1', 'bot'], frame, event });
//
// frame(view) is called once per animation frame:
//   view.prev, view.cur  snapshots of the previous and the current tick (see read());
//                        cur.map changes whenever a new map is dealt (every round), so a
//                        skin that caches the board redraws it when cur.map differs
//   view.alpha           0..1, how far the display is between prev and cur
//   view.P               kernel constants in kernel units (cell, wall, tank size, ...)
//   view.match           { mode, players, seats, round, totals, seed }
//   view.banner          null | { kind: 'countdown', seconds } | { kind: 'result', winner, text }
//   view.paused, view.now
// event(e) is called as things happen, in tick order:
//   { type: 'fire', seat, x, y, angle }        a shot left the barrel
//   { type: 'bounce', owner, x, y }            a bullet reflected off a wall
//   { type: 'destroy', seat, x, y, angle, by } a tank was hit; by = likely shooter or -1
//   { type: 'respawn', seat, x, y }            deathmatch respawn
//   { type: 'roundStart', round } / { type: 'roundEnd', round, winner, text }
// Units: lengths in kernel units (1 cell = P.cell), angles in 1/65536 turns, 0 along +x,
// positive toward +y (screen down).
/* global WASM_B64 */
const RicoArena = (() => {
  'use strict';

  const MODES = {
    duel: { mode: 0, players: 2 },
    ffa: { mode: 1, players: 4 },
    teams: { mode: 2, players: 4 },
    dm4: { mode: 3, players: 4 },
  };
  const SNAP = 325 + 8 * 384; // snapshot layout: crates/arena-wasm/src/lib.rs (kernel v3 and later)
  const STEP = 1000 / 60;
  const RESULT_HOLD_MS = 1800;

  let X = null;
  let lastView = null; // the last frame handed to the renderer, for tests (RicoArena.view)
  let mapSerial = 0; // bumped for every new map; a skin redraws its cached board when it changes
  let P = null;

  async function boot() {
    if (X) return X;
    const bytes = Uint8Array.from(atob(WASM_B64), (c) => c.charCodeAt(0));
    X = (await WebAssembly.instantiate(bytes, {})).instance.exports;
    P = Object.freeze({
      halfLength: X.arena_param(0), halfWidth: X.arena_param(1), reach: X.arena_param(2),
      barrelHalf: X.arena_param(3), bulletR: X.arena_param(4), wall: X.arena_param(5),
      cell: X.arena_param(6), countdown: X.arena_param(7), levels: X.arena_param(12),
      bulletLife: X.arena_param(11),
    });
    return X;
  }

  function read() {
    const v = new Int32Array(X.memory.buffer, X.arena_snapshot(), SNAP);
    const s = {
      map: mapSerial, tick: v[0], phase: v[1], timer: v[2], playTicks: v[3], overtime: v[4], outcome: v[5],
      cols: v[6], rows: v[7], players: v[8], nb: v[9],
      destroyed: v[10], fired: v[11], respawned: v[12], mode: v[13],
      active: Array.from(v.subarray(16, 32)), hwall: Array.from(v.subarray(32, 49)), vwall: Array.from(v.subarray(49, 65)),
      tanks: [], bullets: [],
    };
    for (let i = 0; i < s.players; i++) {
      const o = 65 + 8 * i;
      s.tanks.push({ x: v[o], y: v[o + 1], angle: v[o + 2], alive: v[o + 3] === 1, side: v[o + 4], respawn: v[o + 5], score: v[o + 6] });
    }
    for (let k = 0; k < s.nb; k++) {
      const o = 325 + 8 * k;
      s.bullets.push({ id: v[o], x: v[o + 1], y: v[o + 2], vx: v[o + 3], vy: v[o + 4], life: v[o + 5], owner: v[o + 6] & 255, armed: ((v[o + 6] >> 8) & 1) === 1 });
    }
    return s;
  }

  // ---- geometry helpers for renderers --------------------------------------------------
  const bit = (row, c) => (row >>> c) & 1;
  /** Is cell (c, r) part of the arena? */
  const isActive = (s, c, r) => r >= 0 && r < s.rows && c >= 0 && c < s.cols && bit(s.active[r], c) === 1;
  /** Wall segments in kernel units: { x0, y0, x1, y1, horizontal } along cell edges. */
  function walls(s) {
    const out = [];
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
  const angleRad = (a) => (a / 65536) * 2 * Math.PI;
  const lerp = (a, b, t) => a + (b - a) * t;
  /** Shortest-arc interpolation of two kernel angles, in radians. */
  function lerpAngle(a, b, t) {
    let d = ((b - a) % 65536 + 65536) % 65536;
    if (d > 32768) d -= 65536;
    return angleRad(a + d * t);
  }
  /** Tank i drawn between ticks: { x, y, rad, alive }. A tank that just (re)appeared or
   * died is not interpolated. */
  function tankAt(view, i) {
    const b = view.cur.tanks[i];
    const a = view.prev && view.prev.tanks[i];
    if (!a || !a.alive || !b.alive) return { x: b.x, y: b.y, rad: angleRad(b.angle), alive: b.alive };
    return { x: lerp(a.x, b.x, view.alpha), y: lerp(a.y, b.y, view.alpha), rad: lerpAngle(a.angle, b.angle, view.alpha), alive: true };
  }
  /** Bullets drawn between ticks (matched by id): [{ id, x, y, owner, armed, life }]. */
  function bulletsAt(view) {
    const before = new Map();
    if (view.prev) for (const b of view.prev.bullets) before.set(b.id, b);
    return view.cur.bullets.map((b) => {
      const a = before.get(b.id);
      // A bounce changes direction inside the tick; straight-line blending would cut the
      // corner, so a bullet that reflected is drawn where it is now.
      const straight = a && Math.sign(a.vx) === Math.sign(b.vx) && Math.sign(a.vy) === Math.sign(b.vy);
      return straight ? { ...b, x: lerp(a.x, b.x, view.alpha), y: lerp(a.y, b.y, view.alpha) } : { ...b };
    });
  }

  // ---- input ---------------------------------------------------------------------------
  const down = new Set();
  const pendingFire = { p1: false, p2: false };
  const GAME_KEYS = new Set(['KeyW', 'KeyA', 'KeyS', 'KeyD', 'Space', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Enter', 'NumpadEnter']);
  const typing = (t) => t instanceof HTMLInputElement && (t.type === 'text' || t.type === 'search' || t.type === 'number') || t instanceof HTMLTextAreaElement;
  addEventListener('keydown', (e) => {
    if (typing(e.target)) return;
    if (GAME_KEYS.has(e.code)) e.preventDefault();
    if (!e.repeat) {
      if (e.code === 'Space') pendingFire.p1 = true;
      if (e.code === 'Enter' || e.code === 'NumpadEnter') pendingFire.p2 = true;
    }
    down.add(e.code);
  });
  addEventListener('keyup', (e) => {
    if (GAME_KEYS.has(e.code) && !typing(e.target)) e.preventDefault();
    down.delete(e.code);
  });
  addEventListener('blur', () => down.clear());
  const axis = (pos, neg) => (down.has(pos) ? 1 : 0) - (down.has(neg) ? 1 : 0);
  /** Touch or on-screen controls can drive a human seat through this. */
  const virtual = { p1: { mv: 0, turn: 0 }, p2: { mv: 0, turn: 0 } };
  function humanInput(who) {
    const k = who === 'p1' ? ['KeyW', 'KeyS', 'KeyD', 'KeyA'] : ['ArrowUp', 'ArrowDown', 'ArrowRight', 'ArrowLeft'];
    const fire = pendingFire[who];
    pendingFire[who] = false;
    const mv = Math.max(-1, Math.min(1, axis(k[0], k[1]) + virtual[who].mv));
    const turn = Math.max(-1, Math.min(1, axis(k[2], k[3]) + virtual[who].turn));
    return { mv: Math.round(mv * P.levels), turn: Math.round(turn * P.levels), fire };
  }

  // ---- match ---------------------------------------------------------------------------
  const randomSeed = () =>
    BigInt(Math.floor(Math.random() * 2 ** 32)) * 4294967296n + BigInt(Math.floor(Math.random() * 2 ** 32));

  async function run(opts) {
    await boot();
    const frameCb = opts.frame || (() => {});
    const eventCb = opts.event || (() => {});
    const match = { mode: 'duel', players: 2, seats: [], round: 0, totals: [0, 0, 0, 0], seed: 1n };
    let prev = null;
    let cur = null;
    let hold = null;
    let paused = false;
    let pausedAt = 0;
    let acc = 0;

    function configure(mode, seats, seed) {
      const m = MODES[mode] || MODES.duel;
      match.mode = MODES[mode] ? mode : 'duel';
      match.players = m.players;
      const fill = ['p1', 'bot', 'bot', 'bot'];
      match.seats = Array.from({ length: m.players }, (_, i) => (seats && seats[i]) || fill[i]);
      match.seed = seed ?? randomSeed();
      match.round = 0;
      match.totals = [0, 0, 0, 0];
      startRound();
    }

    function startRound() {
      const m = MODES[match.mode];
      if (X.arena_new(m.mode, m.players, 0, X.arena_round_seed(match.seed, match.round)) !== 0) throw new Error('invalid mode');
      mapSerial += 1;
      cur = read();
      prev = null;
      hold = null;
      acc = 0;
      eventCb({ type: 'roundStart', round: match.round });
    }

    function step() {
      match.seats.forEach((who, seat) => {
        if (who === 'bot') { X.arena_bot(seat); return; }
        const i = who === 'p1' || who === 'p2' ? humanInput(who) : { mv: 0, turn: 0, fire: false };
        X.arena_input(seat, i.mv, i.turn, i.fire ? 1 : 0, 0);
      });
      X.arena_step();
      prev = cur;
      cur = read();
      emitEvents(prev, cur);
      if (cur.phase === 4) finishRound();
    }

    function emitEvents(a, b) {
      for (let i = 0; i < b.players; i++) {
        const t = b.tanks[i];
        if ((b.fired >> i) & 1) {
          const rad = angleRad(t.angle);
          eventCb({ type: 'fire', seat: i, x: t.x + Math.cos(rad) * P.reach, y: t.y + Math.sin(rad) * P.reach, angle: t.angle });
        }
        if ((b.destroyed >> i) & 1) {
          const p = a.tanks[i].alive ? a.tanks[i] : t;
          eventCb({ type: 'destroy', seat: i, x: p.x, y: p.y, angle: p.angle, by: shooter(a, b, p) });
        }
        if ((b.respawned >> i) & 1) eventCb({ type: 'respawn', seat: i, x: t.x, y: t.y });
      }
      const before = new Map(a.bullets.map((x) => [x.id, x]));
      for (const bl of b.bullets) {
        const o = before.get(bl.id);
        if (o && (Math.sign(o.vx) !== Math.sign(bl.vx) || Math.sign(o.vy) !== Math.sign(bl.vy))) {
          eventCb({ type: 'bounce', owner: bl.owner, x: bl.x, y: bl.y });
        }
      }
    }

    /** Owner of the bullet that vanished nearest to a destroyed tank (the snapshot does not
     * name the shooter; this is for display only), or -1. */
    function shooter(a, b, p) {
      const alive = new Set(b.bullets.map((x) => x.id));
      let best = -1, bestD = Infinity;
      for (const bl of a.bullets) {
        if (alive.has(bl.id)) continue;
        const d = (bl.x - p.x) ** 2 + (bl.y - p.y) ** 2;
        if (d < bestD) { bestD = d; best = bl.owner; }
      }
      return bestD <= (3 * P.halfLength) ** 2 ? best : -1;
    }

    function finishRound() {
      cur.tanks.forEach((t, i) => { match.totals[i] += t.score; });
      let text = '平局';
      let winner = -1;
      if (cur.outcome >= 0) {
        winner = cur.outcome;
        text = cur.mode === 2 ? `${winner === 0 ? '甲' : '乙'}队获胜` : `${winner + 1} 号获胜`;
      }
      hold = { until: performance.now() + RESULT_HOLD_MS, winner, text };
      eventCb({ type: 'roundEnd', round: match.round, winner, text });
    }

    function banner() {
      if (hold) return { kind: 'result', winner: hold.winner, text: hold.text };
      if (cur && cur.phase === 0) return { kind: 'countdown', seconds: Math.ceil(cur.timer / 60) };
      return null;
    }

    let last = performance.now();
    function frame(now) {
      const dt = Math.min(100, now - last);
      last = now;
      if (hold && !paused && now >= hold.until) { match.round += 1; startRound(); }
      if (!paused && !hold && cur) {
        acc += dt;
        while (acc >= STEP) {
          step();
          acc -= STEP;
          if (hold) { acc = 0; break; }
        }
      }
      const alpha = paused || hold || !prev ? 1 : Math.min(1, acc / STEP);
      try {
        lastView = { prev: prev || cur, cur, alpha, P, match, banner: banner(), paused, now };
        frameCb(lastView);
      } catch (err) {
        console.error(err);
      }
      requestAnimationFrame(frame);
    }

    configure(opts.mode || 'duel', opts.seats, opts.seed);
    requestAnimationFrame(frame);
    return {
      match,
      P,
      virtual,
      setMode(mode, seats) { configure(mode, seats); },
      setSeats(seats) { match.seats = match.seats.map((s, i) => seats[i] || s); },
      restart() { configure(match.mode, match.seats); },
      pause(on = !paused) {
        // The result banner waits while paused instead of running out behind the pause.
        if (on && !paused) pausedAt = performance.now();
        if (!on && paused && hold) hold.until += performance.now() - pausedAt;
        paused = on;
        return paused;
      },
      get paused() { return paused; },
    };
  }

  // ---- page helpers --------------------------------------------------------------------
  /** Running score per seat: past rounds plus the round in play (totals already include it
   * once the result shows). */
  function scores(view) {
    const done = view.banner && view.banner.kind === 'result';
    return view.match.totals.slice(0, view.match.players).map((t, i) => t + (done ? 0 : view.cur.tanks[i].score));
  }
  /** A phone or tablet with no mouse and, most likely, no keyboard. */
  const touchOnly = () => matchMedia('(pointer: coarse)').matches && !matchMedia('(any-pointer: fine)').matches;
  /** Seats for a mode and a "who plays" choice: solo (you vs the computer), duo (two
   * players on one keyboard, plus bots in four-player modes) or watch (all computer). */
  function seatsFor(mode, who) {
    const n = (MODES[mode] || MODES.duel).players;
    const first = who === 'watch' ? [] : who === 'duo' ? ['p1', 'p2'] : ['p1'];
    return Array.from({ length: n }, (_, i) => first[i] || 'bot');
  }
  // ---- skins: switchable visual themes over one game -------------------------------------
  // A skin is one visual direction (G3 kept all three, with a switch). Its markup and <style>
  // sit in <template id="skin-NAME">, cloned into a shadow root so its CSS and ids stay its
  // own; its script registers skin(NAME, label, factory), and factory(root, host) returns
  // { frame(view), event(e) }. shell() mounts every skin, runs ONE game for all of them,
  // shows one at a time (the others get no frames) and wires each skin's controls when
  // present: select#mode, select#who, select#skin, button#restart, button#pause, #touch.
  // The skin is chosen by the URL hash (#blueprint), then the viewer's last choice, then
  // opts.default; T cycles through skins and P pauses.
  const skins = new Map();
  function skin(name, label, factory) { skins.set(name, { name, label, factory }); }

  async function shell(opts = {}) {
    const mount = opts.mount || document.body;
    const names = [...skins.keys()];
    const store = {
      get() { try { return JSON.parse(localStorage.getItem('rico-arena') || '{}') || {}; } catch { return {}; } },
      set(v) { try { localStorage.setItem('rico-arena', JSON.stringify({ ...store.get(), ...v })); } catch { /* storage unavailable */ } },
    };
    const saved = store.get();
    const fromHash = () => { const h = location.hash.slice(1); return skins.has(h) ? h : null; };
    let active = fromHash() || (skins.has(saved.skin) ? saved.skin : null) || (skins.has(opts.default) ? opts.default : names[0]);
    let mode = saved.mode in MODES ? saved.mode : 'duel';
    let who = ['solo', 'duo', 'watch'].includes(saved.who) ? saved.who : 'solo';
    if (touchOnly()) who = 'watch';

    const mounted = new Map();
    for (const s of skins.values()) {
      const host = document.createElement('div');
      host.className = 'rico-skin';
      host.dataset.skin = s.name;
      host.hidden = s.name !== active;
      mount.append(host);
      const root = host.attachShadow({ mode: 'open' });
      root.append(document.getElementById(`skin-${s.name}`).content.cloneNode(true));
      mounted.set(s.name, { ...s, host, root, api: s.factory(root, host) });
    }
    const each = (fn) => { for (const m of mounted.values()) fn(m); };
    const ctl = (m, id) => m.root.getElementById(id);

    let game = null;
    function syncControls() {
      each((m) => {
        const modeEl = ctl(m, 'mode'), whoEl = ctl(m, 'who'), skinEl = ctl(m, 'skin'), pause = ctl(m, 'pause'), touch = ctl(m, 'touch');
        if (modeEl) modeEl.value = mode;
        if (whoEl) whoEl.value = who;
        if (skinEl) skinEl.value = active;
        if (pause) {
          pause.dataset.label ??= pause.textContent;
          const on = !!(game && game.paused);
          pause.textContent = on ? '继续' : pause.dataset.label;
          pause.setAttribute('aria-pressed', String(on));
        }
        if (touch) touch.hidden = !touchOnly();
      });
    }
    function show(name) {
      if (!mounted.has(name)) return;
      const switched = name !== active;
      active = name;
      each((m) => { m.host.hidden = m.name !== name; });
      const m = mounted.get(name);
      document.title = `RicoArena ${m.label}`;
      if (location.hash.slice(1) !== name) history.replaceState(null, '', `#${name}`);
      store.set({ skin: name });
      // the skin coming in starts its effects from a clean slate, as at a round start
      if (switched && game) m.api.event({ type: 'roundStart', round: game.match.round, switched: true });
      syncControls();
    }
    const cycle = () => show(names[(names.indexOf(active) + 1) % names.length]);

    each((m) => {
      const modeEl = ctl(m, 'mode'), whoEl = ctl(m, 'who'), skinEl = ctl(m, 'skin'), restart = ctl(m, 'restart'), pause = ctl(m, 'pause');
      if (skinEl) {
        skinEl.replaceChildren(...[...mounted.values()].map((x) => new Option(x.label, x.name)));
        skinEl.addEventListener('change', () => { show(skinEl.value); skinEl.blur(); });
      }
      const apply = () => { store.set({ mode, who }); game.setMode(mode, seatsFor(mode, who)); syncControls(); };
      if (modeEl) modeEl.addEventListener('change', () => { mode = modeEl.value; apply(); modeEl.blur(); });
      if (whoEl) whoEl.addEventListener('change', () => { who = whoEl.value; apply(); whoEl.blur(); });
      if (restart) restart.addEventListener('click', () => { game.restart(); restart.blur(); });
      if (pause) pause.addEventListener('click', () => { game.pause(); syncControls(); pause.blur(); });
    });
    addEventListener('keydown', (e) => {
      if (e.repeat || e.ctrlKey || e.metaKey || e.altKey || !game) return;
      if (e.code === 'KeyP') { game.pause(); syncControls(); }
      if (e.code === 'KeyT') cycle();
    });
    addEventListener('hashchange', () => { const h = fromHash(); if (h && h !== active) show(h); });

    game = await run({
      mode,
      seats: seatsFor(mode, who),
      frame: (view) => mounted.get(active).api.frame(view),
      event: (e) => mounted.get(active).api.event(e),
    });
    show(active);
    return { game, show, cycle, get active() { return active; } };
  }

  return {
    run, shell, skin, boot, MODES, walls, isActive, tankAt, bulletsAt, angleRad, lerpAngle, scores, touchOnly, seatsFor,
    get P() { return P; },
    get view() { return lastView; },
  };
})();
