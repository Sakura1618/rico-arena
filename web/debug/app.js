// RicoArena debug page: runs the real kernel (WASM) at 60 tick/s and draws its state.
// WASM_B64 is injected by scripts/build-debug-page.mjs.
/* global WASM_B64 */
(async () => {
  'use strict';
  const $ = (id) => document.getElementById(id);
  const status = $('status');

  let X;
  try {
    const bytes = Uint8Array.from(atob(WASM_B64), (c) => c.charCodeAt(0));
    X = (await WebAssembly.instantiate(bytes, {})).instance.exports;
  } catch (err) {
    status.textContent = `内核载入失败：${err.message}`;
    status.classList.add('error');
    return;
  }

  const P = {
    halfLength: X.arena_param(0), halfWidth: X.arena_param(1), reach: X.arena_param(2),
    barrelHalf: X.arena_param(3), bulletR: X.arena_param(4), wall: X.arena_param(5),
    cell: X.arena_param(6), levels: X.arena_param(12),
  };
  const TURN_AU = 869; // only used by the bot's aiming heuristic
  const SNAP = 257;
  const hex64 = (v) => BigInt.asUintN(64, BigInt(v)).toString(16).padStart(16, '0');
  $('kver').textContent = X.arena_kernel_version();
  $('rules').textContent = hex64(X.arena_rules_hash());

  const MODES = {
    duel: { mode: 0, players: 2 }, ffa: { mode: 1, players: 4 }, teams: { mode: 2, players: 4 },
    dm2: { mode: 3, players: 2 }, dm3: { mode: 3, players: 3 }, dm4: { mode: 3, players: 4 },
  };
  const PHASES = ['倒计时', '对战中', '结束延迟', '加时', '已结束'];
  const CONTROLLERS = { p1: '玩家 1', p2: '玩家 2', bot: '电脑', idle: '不动' };

  // ---- persistent per-viewer conveniences ------------------------------------------------
  const store = {
    get(k, d) { try { const v = localStorage.getItem(`arena-debug:${k}`); return v === null ? d : JSON.parse(v); } catch { return d; } },
    set(k, v) { try { localStorage.setItem(`arena-debug:${k}`, JSON.stringify(v)); } catch { /* storage unavailable */ } },
  };

  // ---- match state ------------------------------------------------------------------------
  const randomSeed = () => BigInt(Math.floor(Math.random() * 2 ** 32)) * 4294967296n + BigInt(Math.floor(Math.random() * 2 ** 32));
  const parseSeed = (s) => {
    try { const t = s.trim(); return BigInt.asUintN(64, BigInt(t.startsWith('0x') ? t : (/^[0-9]+$/.test(t) ? t : `0x${t}`))); } catch { return null; }
  };
  const match = { key: 'duel', symmetric: false, seed: 1n, round: 0, totals: [0, 0, 0, 0], seats: [] };
  let snap = null;
  let hold = null; // { until, text } while showing a round result
  let paused = false;
  const pendingFire = { p1: false, p2: false };
  const bots = [0, 1, 2, 3].map(() => ({ mv: 0, turn: 0, wobble: 0 }));

  function defaultSeats(players) {
    return ['p1', 'p2', 'bot', 'bot'].slice(0, players);
  }

  function startRound() {
    const m = MODES[match.key];
    const seed = X.arena_round_seed(match.seed, match.round);
    if (X.arena_new(m.mode, m.players, match.symmetric ? 1 : 0, seed) !== 0) {
      status.textContent = '这个模式和人数组合无效';
      return;
    }
    snap = read();
    renderSeats();
  }

  function newMatch() {
    const key = $('mode').value;
    const seed = parseSeed($('seed').value);
    if (seed === null) {
      $('seed').setCustomValidity('种子要是十进制数或 0x 开头的十六进制数');
      $('seed').reportValidity();
      return;
    }
    $('seed').setCustomValidity('');
    if (key !== match.key || match.seats.length !== MODES[key].players) match.seats = defaultSeats(MODES[key].players);
    Object.assign(match, { key, symmetric: $('sym').checked, seed, round: 0, totals: [0, 0, 0, 0] });
    store.set('mode', key); store.set('sym', match.symmetric); store.set('seats', match.seats);
    hold = null;
    startRound();
  }

  function read() {
    const v = new Int32Array(X.memory.buffer, X.arena_snapshot(), SNAP);
    const s = {
      tick: v[0], phase: v[1], timer: v[2], playTicks: v[3], overtime: v[4], outcome: v[5],
      cols: v[6], rows: v[7], players: v[8], nb: v[9], mode: v[13],
      active: Array.from(v.subarray(16, 32)), hwall: Array.from(v.subarray(32, 49)), vwall: Array.from(v.subarray(49, 65)),
      tanks: [], bullets: [],
    };
    for (let i = 0; i < s.players; i++) {
      const o = 65 + 8 * i;
      s.tanks.push({ x: v[o], y: v[o + 1], angle: v[o + 2], alive: v[o + 3] === 1, side: v[o + 4], respawn: v[o + 5], score: v[o + 6] });
    }
    for (let k = 0; k < s.nb; k++) {
      const o = 97 + 8 * k;
      s.bullets.push({ id: v[o], x: v[o + 1], y: v[o + 2], owner: v[o + 6], armed: v[o + 7] === 1 });
    }
    return s;
  }

  // ---- input --------------------------------------------------------------------------------
  const down = new Set();
  const KEYMAP = {
    KeyW: 1, KeyS: 1, KeyA: 1, KeyD: 1, Space: 1, ArrowUp: 1, ArrowDown: 1, ArrowLeft: 1, ArrowRight: 1, Enter: 1, NumpadEnter: 1,
  };
  // Only the seed field keeps the keyboard. Selects and checkboxes give focus back after a
  // change, and game keys never reach them, so arrows and Space cannot restart the match.
  addEventListener('change', (e) => {
    const el = e.target;
    if (el instanceof HTMLSelectElement || (el instanceof HTMLInputElement && el.type === 'checkbox')) el.blur();
  });
  addEventListener('keydown', (e) => {
    if (e.target instanceof HTMLInputElement && e.target.type === 'text') return;
    if (KEYMAP[e.code]) e.preventDefault();
    if (!e.repeat) {
      if (e.code === 'Space') pendingFire.p1 = true;
      if (e.code === 'Enter' || e.code === 'NumpadEnter') pendingFire.p2 = true;
      if (e.code === 'KeyP') togglePause();
      if (e.code === 'KeyN' && paused) singleStep();
    }
    down.add(e.code);
  });
  addEventListener('keyup', (e) => {
    // Space activates a focused checkbox or button on key-up; game keys must not.
    if (KEYMAP[e.code] && !(e.target instanceof HTMLInputElement && e.target.type === 'text')) e.preventDefault();
    down.delete(e.code);
  });
  addEventListener('blur', () => down.clear());

  const axis = (pos, neg) => (down.has(pos) ? 1 : 0) - (down.has(neg) ? 1 : 0);
  function humanInput(who) {
    const keys = who === 'p1' ? ['KeyW', 'KeyS', 'KeyD', 'KeyA'] : ['ArrowUp', 'ArrowDown', 'ArrowRight', 'ArrowLeft'];
    const fire = pendingFire[who];
    pendingFire[who] = false;
    return { mv: axis(keys[0], keys[1]) * P.levels, turn: axis(keys[2], keys[3]) * P.levels, fire };
  }

  // A deliberately simple opponent: turn toward the nearest enemy, drive, shoot when aimed.
  function botInput(seat, decide) {
    const b = bots[seat];
    const me = snap.tanks[seat];
    if (!decide) return { mv: b.mv, turn: b.turn, fire: false };
    let best = null;
    for (const [j, t] of snap.tanks.entries()) {
      if (j === seat || !t.alive || t.side === me.side) continue;
      const d = Math.hypot(t.x - me.x, t.y - me.y);
      if (!best || d < best.d) best = { t, d };
    }
    if (!best) { b.mv = 0; b.turn = 0; return { mv: 0, turn: 0, fire: false }; }
    if (Math.random() < 0.02) b.wobble = (Math.random() - 0.5) * 16000;
    const want = (Math.atan2(best.t.y - me.y, best.t.x - me.x) / (2 * Math.PI)) * 65536 + b.wobble;
    const diff = ((((want - me.angle) % 65536) + 98304) % 65536) - 32768;
    b.turn = Math.max(-P.levels, Math.min(P.levels, Math.round((diff / TURN_AU) * P.levels)));
    b.mv = Math.abs(diff) < 9000 && best.d > 1.2 * P.cell ? P.levels : Math.abs(diff) < 9000 ? 0 : Math.round(P.levels * 0.3);
    const fire = Math.abs(diff - b.wobble) < 900 && best.d < 5 * P.cell && Math.random() < 0.12;
    return { mv: b.mv, turn: b.turn, fire };
  }

  // ---- simulation ---------------------------------------------------------------------------
  function tick() {
    const decide = snap.tick % 2 === 0; // AI decides at 30 Hz (R-AI-002)
    match.seats.forEach((who, seat) => {
      let i = { mv: 0, turn: 0, fire: false };
      if (who === 'p1' || who === 'p2') i = humanInput(who);
      else if (who === 'bot' && snap.tanks[seat]?.alive) i = botInput(seat, decide);
      X.arena_input(seat, i.mv, i.turn, i.fire ? 1 : 0);
    });
    X.arena_step();
    snap = read();
    if (snap.phase === 4) finishRound();
  }

  function finishRound() {
    snap.tanks.forEach((t, i) => { match.totals[i] += t.score; });
    let text = '平局';
    if (snap.outcome >= 0) {
      if (snap.mode === 2) text = `${snap.outcome === 0 ? '甲' : '乙'}队获胜`;
      else text = `座位 ${snap.outcome + 1}（${CONTROLLERS[match.seats[snap.outcome]] ?? ''}）获胜`;
    }
    hold = { until: performance.now() + 1800, text };
  }

  function togglePause() {
    paused = !paused;
    $('pause').textContent = paused ? '继续' : '暂停';
    $('stepBtn').disabled = !paused;
  }
  function singleStep() { if (snap && snap.phase !== 4) tick(); }

  // ---- panel --------------------------------------------------------------------------------
  function renderSeats() {
    const box = $('seats');
    box.replaceChildren();
    match.seats.forEach((who, seat) => {
      const sw = document.createElement('span');
      sw.className = 'swatch';
      sw.style.background = `var(--seat${seat})`;
      const sel = document.createElement('select');
      sel.id = `seat${seat}`;
      sel.setAttribute('aria-label', `座位 ${seat + 1} 由谁操作`);
      for (const [v, name] of Object.entries(CONTROLLERS)) sel.add(new Option(`座位 ${seat + 1} · ${name}`, v, false, v === who));
      sel.addEventListener('change', () => { match.seats[seat] = sel.value; store.set('seats', match.seats); });
      const sc = document.createElement('span');
      sc.className = 'score';
      sc.id = `score${seat}`;
      box.append(sw, sel, sc);
    });
  }

  let lastPanel = 0;
  function updatePanel(now) {
    if (now - lastPanel < 100 || !snap) return;
    lastPanel = now;
    const ph = $('phase');
    ph.innerHTML = '';
    const pill = document.createElement('span');
    pill.className = `pill ${snap.phase === 1 || snap.phase === 3 ? 'play' : 'wait'}`;
    pill.textContent = PHASES[snap.phase] + (snap.phase === 0 || snap.phase === 2 ? ` ${(snap.timer / 60).toFixed(1)} s` : '');
    ph.append(pill);
    const secs = snap.playTicks / 60;
    $('clock').textContent = `${secs.toFixed(1)} s${snap.overtime ? ` + 加时 ${(snap.overtime / 60).toFixed(1)} s` : ''}`;
    $('round').textContent = match.round + 1;
    $('tick').textContent = snap.tick;
    $('bullets').textContent = snap.nb;
    $('hash').textContent = hex64(X.arena_hash());
    snap.tanks.forEach((t, i) => {
      const el = $(`score${i}`);
      if (el) el.textContent = `${t.score} / ${match.totals[i] + (snap.phase === 4 ? 0 : t.score)}`;
    });
    status.textContent = `${MODES[match.key].players} 人 · ${snap.cols}×${snap.rows} 格 · 种子 0x${match.seed.toString(16)}${paused ? ' · 已暂停' : ''}`;
  }

  // ---- drawing ------------------------------------------------------------------------------
  const canvas = $('view');
  const ctx = canvas.getContext('2d');
  let colors = {};
  function readColors() {
    const cs = getComputedStyle(document.documentElement);
    for (const k of ['floor', 'grid', 'void', 'wall', 'ink', 'panel', 'seat0', 'seat1', 'seat2', 'seat3']) colors[k] = cs.getPropertyValue(`--${k}`).trim();
  }
  readColors();
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', readColors);
  new MutationObserver(readColors).observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });

  function draw() {
    const rect = canvas.getBoundingClientRect();
    const dpr = devicePixelRatio || 1;
    const w = Math.max(1, Math.round(rect.width * dpr));
    const h = Math.max(1, Math.round(rect.height * dpr));
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = colors.void;
    ctx.fillRect(0, 0, w, h);
    if (!snap) return;
    const C = P.cell;
    const margin = 0.25 * C;
    const s = Math.min(w / (snap.cols * C + 2 * margin), h / (snap.rows * C + 2 * margin));
    const ox = (w - snap.cols * C * s) / 2;
    const oy = (h - snap.rows * C * s) / 2;
    ctx.setTransform(s, 0, 0, s, ox, oy);
    const bit = (arr, r, c) => (arr[r] >>> c) & 1;

    for (let r = 0; r < snap.rows; r++) {
      for (let c = 0; c < snap.cols; c++) {
        if (!bit(snap.active, r, c)) continue;
        ctx.fillStyle = colors.floor;
        ctx.fillRect(c * C, r * C, C, C);
      }
    }
    if ($('grid').checked) {
      ctx.strokeStyle = colors.grid;
      ctx.lineWidth = 1 / s;
      ctx.beginPath();
      for (let r = 0; r < snap.rows; r++) {
        for (let c = 0; c < snap.cols; c++) {
          if (bit(snap.active, r, c)) ctx.rect(c * C, r * C, C, C);
        }
      }
      ctx.stroke();
    }

    const half = P.wall / 2;
    ctx.fillStyle = colors.wall;
    for (let r = 0; r <= snap.rows; r++) {
      for (let c = 0; c < snap.cols; c++) if (bit(snap.hwall, r, c)) ctx.fillRect(c * C - half, r * C - half, C + 2 * half, 2 * half);
    }
    for (let r = 0; r < snap.rows; r++) {
      for (let c = 0; c <= snap.cols; c++) if (bit(snap.vwall, r, c)) ctx.fillRect(c * C - half, r * C - half, 2 * half, C + 2 * half);
    }

    for (const b of snap.bullets) {
      ctx.beginPath();
      ctx.arc(b.x, b.y, P.bulletR, 0, 2 * Math.PI);
      ctx.fillStyle = colors[`seat${b.owner}`];
      ctx.fill();
      ctx.lineWidth = 1.5 / s;
      ctx.strokeStyle = colors.ink;
      ctx.stroke();
    }

    snap.tanks.forEach((t, i) => {
      if (!t.alive) return;
      ctx.save();
      ctx.translate(t.x, t.y);
      ctx.rotate((t.angle / 65536) * 2 * Math.PI);
      ctx.fillStyle = colors[`seat${i}`];
      ctx.fillRect(-P.halfLength, -P.halfWidth, 2 * P.halfLength, 2 * P.halfWidth);
      ctx.fillRect(P.halfLength, -P.barrelHalf, P.reach - P.halfLength, 2 * P.barrelHalf);
      ctx.lineWidth = 1.5 / s;
      ctx.strokeStyle = colors.ink;
      ctx.strokeRect(-P.halfLength, -P.halfWidth, 2 * P.halfLength, 2 * P.halfWidth);
      ctx.restore();
      ctx.save();
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.font = `600 ${Math.round(13 * dpr)}px ${getComputedStyle(document.body).getPropertyValue('--font-data') || 'monospace'}`;
      ctx.fillStyle = colors.panel;
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(String(i + 1), ox + t.x * s, oy + t.y * s);
      ctx.restore();
    });
  }

  function updateBanner(now) {
    const banner = $('banner');
    const text = $('bannerText');
    if (hold) {
      banner.hidden = false;
      text.className = '';
      text.textContent = hold.text;
    } else if (snap && snap.phase === 0) {
      banner.hidden = false;
      text.className = 'count';
      text.textContent = String(Math.ceil(snap.timer / 60));
    } else {
      banner.hidden = true;
    }
    if (hold && now >= hold.until) {
      hold = null;
      match.round += 1;
      startRound();
    }
  }

  // ---- main loop ----------------------------------------------------------------------------
  const STEP = 1000 / 60;
  let acc = 0;
  let last = performance.now();
  function frame(now) {
    const dt = Math.min(100, now - last);
    last = now;
    if (!paused && !hold && snap) {
      acc += dt * Number($('speed').value);
      while (acc >= STEP) {
        tick();
        acc -= STEP;
        if (hold) { acc = 0; break; }
      }
    }
    updateBanner(now);
    draw();
    updatePanel(now);
    requestAnimationFrame(frame);
  }

  // ---- wiring -------------------------------------------------------------------------------
  $('mode').value = store.get('mode', 'duel') in MODES ? store.get('mode', 'duel') : 'duel';
  $('sym').checked = !!store.get('sym', false);
  $('seed').value = `0x${randomSeed().toString(16)}`;
  const savedSeats = store.get('seats', null);
  match.key = $('mode').value;
  match.seats = Array.isArray(savedSeats) && savedSeats.length === MODES[match.key].players && savedSeats.every((s) => s in CONTROLLERS)
    ? savedSeats : defaultSeats(MODES[match.key].players);
  $('restart').addEventListener('click', () => { newMatch(); $('restart').blur(); });
  $('reroll').addEventListener('click', () => { $('seed').value = `0x${randomSeed().toString(16)}`; newMatch(); });
  $('mode').addEventListener('change', newMatch);
  $('sym').addEventListener('change', newMatch);
  $('pause').addEventListener('click', () => { togglePause(); $('pause').blur(); });
  $('stepBtn').addEventListener('click', singleStep);
  newMatch();
  requestAnimationFrame(frame);
})();
