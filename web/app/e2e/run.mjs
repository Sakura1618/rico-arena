// End-to-end checks of the web app in the installed Chrome (playwright-core, no browser
// download). Every check runs under all three themes and screenshots each page.
//
//   node e2e/run.mjs [--base http://127.0.0.1:8770] [--out e2e/out] [--only play,replay,league,training,phone] [--ci]
//
// --ci: CI machines have no GPU and two cores, so checks that time drawing (frame rate,
// a seek with its frame drawn) are reported there without failing the run; functional
// checks and the kernel side of seeking (50 ms) still fail it.
//
// Without a server at --base (the app served as static files) the league and training
// checks are skipped. Exit code 1 when any check fails. Results: <out>/results.json.
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { chromium } from 'playwright-core';

const arg = (name, dflt) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : dflt;
};
const BASE = arg('--base', 'http://127.0.0.1:8770');
// a server's root, or one HTML file (the single-file build)
const at = (route) => (BASE.endsWith(".html") ? `${BASE}#${route}` : `${BASE}/#${route}`);
const OUT = arg('--out', 'e2e/out');
const ONLY = (arg('--only', 'play,replay,league,training,phone') || '').split(',');
const THEMES = (arg('--themes', 'blueprint,neon,diorama') || '').split(',');
mkdirSync(OUT, { recursive: true });

const CI = process.argv.includes('--ci');
const results = [];
let failed = 0;
function check(name, ok, detail, frameRate = false) {
  const soft = frameRate && CI;
  results.push({ name, ok: !!ok, detail, soft });
  if (!ok && !soft) failed++;
  const tag = ok ? 'ok  ' : soft ? 'note' : 'FAIL';
  console.log(`${tag} ${name}${detail !== undefined ? ` — ${typeof detail === 'string' ? detail : JSON.stringify(detail)}` : ''}`);
}

const browser = await chromium.launch({
  channel: 'chrome',
  headless: true,
  args: ['--autoplay-policy=no-user-gesture-required', '--disable-renderer-backgrounding', '--disable-background-timer-throttling'],
});
const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
const errors = [];
async function page(theme) {
  const p = await context.newPage();
  p.on('pageerror', (e) => errors.push(`${theme}: ${e.message}`));
  p.on('console', (m) => {
    if (m.type() === 'error' && !/Failed to load resource|ERR_CONNECTION_REFUSED|WebSocket/.test(m.text())) errors.push(`${theme}: ${m.text()}`);
  });
  await p.addInitScript((t) => localStorage.setItem('rico-arena', JSON.stringify({ theme: t })), theme);
  return p;
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// page.waitForFunction evaluates its predicate with eval inside the page, which the server's
// Content-Security-Policy forbids (no 'unsafe-eval'); page.evaluate is not subject to it. So
// the checks poll with evaluate and the app is tested under its real policy.
async function waitFor(p, fn, arg, { timeout = 30000 } = {}) {
  const end = Date.now() + timeout;
  for (;;) {
    const v = await p.evaluate(fn, arg).catch((e) => {
      if (/context was destroyed|navigation/i.test(e.message)) return undefined;
      throw e;
    });
    if (v) return v;
    if (Date.now() > end) throw new Error(`timed out after ${timeout} ms: ${String(fn).slice(0, 160)}`);
    await sleep(50);
  }
}
const hasServer = !BASE.endsWith('.html') && (await fetch(`${BASE}/api/info`).then((r) => r.ok).catch(() => false));
console.log(`base ${BASE}, server ${hasServer ? 'up' : 'absent'}`);

for (const theme of THEMES) {
  // ---- 真人对战: four bots, stable 60 frames, interpolation on fast screens. Deathmatch:
  // its rounds last 3,600 ticks of play, so no result banner pauses the game mid-check ----
  if (ONLY.includes('play')) {
    const p = await page(theme);
    await p.goto(at('play'));
    await waitFor(p, () => window.__game, null, { timeout: 15000 });
    await p.selectOption('#mode', 'dm4');
    for (let s = 0; s < 4; s++) await p.selectOption(`select[data-seat="${s}"]`, 'builtin');
    await waitFor(p, () => window.__game.lastView && window.__game.lastView.cur.phase === 1, null, { timeout: 15000 });
    const theme0 = await p.evaluate(() => document.documentElement.dataset.theme);
    check(`${theme} play: theme applied`, theme0 === theme, theme0);
    await sleep(2000); // steady state: fonts and caches warm
    await p.evaluate(() => { window.__game.frameTimes.length = 0; });
    await sleep(6000);
    const fr = await p.evaluate(() => {
      const t = window.__game.frameTimes.slice(1);
      const s = [...t].sort((a, b) => a - b);
      const mean = t.reduce((a, b) => a + b, 0) / t.length;
      const v = window.__game.lastView;
      return { frames: t.length, fps: 1000 / mean, p99: s[Math.floor(s.length * 0.99)], over33: t.filter((x) => x > 33.4).length, tick: v.cur.tick, players: v.cur.players };
    });
    check(`${theme} play: 4 tanks, at least 60 fps`, fr.players === 4 && fr.fps >= 59, fr, true);
    check(`${theme} play: no frame longer than two 60 Hz frames`, fr.over33 === 0, fr, true);
    // interpolation: between ticks the drawn position moves smoothly (alpha strictly between 0 and 1 on some frames)
    const alphas = await p.evaluate(async () => {
      const seen = [];
      for (let i = 0; i < 60; i++) {
        await new Promise((r) => requestAnimationFrame(r));
        seen.push(window.__game.lastView.alpha);
      }
      return seen;
    });
    const mid = alphas.filter((a) => a > 0.05 && a < 0.95).length;
    check(`${theme} play: frames between ticks are interpolated`, mid > 0, { framesBetweenTicks: mid, of: alphas.length }, true);
    // theme switch keeps the game going
    const before = await p.evaluate(() => window.__game.lastView.cur.tick);
    await p.keyboard.press('KeyT');
    await sleep(500);
    const after = await p.evaluate(() => ({ tick: window.__game.lastView.cur.tick, theme: document.documentElement.dataset.theme }));
    check(`${theme} play: T switches theme, game continues`, after.theme !== theme && after.tick > before, after);
    await p.keyboard.press('KeyT');
    await p.keyboard.press('KeyT');
    await sleep(300);
    await p.screenshot({ path: join(OUT, `${theme}-play.png`) });
    // keyboard control of a human seat
    await p.selectOption('#mode', 'duel');
    await p.selectOption('select[data-seat="0"]', 'p1');
    await waitFor(p, () => window.__game.lastView && window.__game.lastView.cur.phase === 1 && window.__game.lastView.cur.players === 2, null, { timeout: 15000 });
    const a = await p.evaluate(() => ({ ...window.__game.lastView.cur.tanks[0] }));
    await p.keyboard.down('KeyW');
    await sleep(500);
    await p.keyboard.up('KeyW');
    await p.keyboard.down('KeyD');
    await sleep(250);
    await p.keyboard.up('KeyD');
    const b = await p.evaluate(() => ({ ...window.__game.lastView.cur.tanks[0], cell: window.__game.k.P.cell }));
    check(`${theme} play: keyboard drives 1P`, Math.hypot(b.x - a.x, b.y - a.y) > b.cell * 0.05 && b.angle !== a.angle, { moved: (Math.hypot(b.x - a.x, b.y - a.y) / b.cell).toFixed(2), turned: b.angle - a.angle });
    // weapons (rulebook v2): crates next to the tanks at the start of every round, so four
    // built-in bots reach them before the round ends; they pick them up and fire them
    await p.selectOption('#mode', 'ffa');
    for (let s = 0; s < 4; s++) await p.selectOption(`select[data-seat="${s}"]`, 'builtin');
    const arms = await p.evaluate(async () => {
      const g = window.__game, kinds = new Set(), held = new Set();
      let last = -1, hud = false;
      const t0 = performance.now();
      // stops as soon as weapons were held, fired and shown; 40 s at most
      const done = () => held.size >= 3 && [...kinds].some((k) => k > 1) && hud;
      while (performance.now() - t0 < 40000 && !done()) {
        await new Promise((r) => requestAnimationFrame(r));
        const s = g.lastView.cur;
        if (s.phase === 1 && s.playTicks < 10 && g.match.round !== last) {
          last = g.match.round;
          g.k.x.arena_debug_crates(last * 3);
        }
        for (const x of s.bullets) kinds.add(x.kind);
        for (const t of s.tanks) for (const w of t.held) if (w) held.add(w);
        if (s.tanks.some((t) => t.shield > 0)) held.add(7);
        hud ||= !!document.querySelector('[data-testid^="arms-"]');
      }
      return { weapons: g.lastView.cur.weapons, kinds: [...kinds].sort(), held: [...held].sort(), hud, rounds: last + 1, seconds: Math.round(performance.now() - t0) / 1000 };
    });
    check(`${theme} play: weapons are picked up, fired and drawn`, arms.weapons && arms.held.length >= 3 && arms.kinds.some((k) => k > 1) && arms.hud, arms);
    await p.screenshot({ path: join(OUT, `${theme}-weapons.png`) });
    await p.close();
  }

  // ---- 观战与回放: a 3,600+ tick replay dragged anywhere within 50 ms ----
  if (ONLY.includes('replay')) {
    const p = await page(theme);
    await p.goto(at('replay'));
    await waitFor(p, () => window.__replay, null, { timeout: 15000 });
    await p.click('#sample');
    await waitFor(p, () => window.__replay.player.meta, null, { timeout: 20000 });
    const meta = await p.evaluate(() => window.__replay.player.meta);
    check(`${theme} replay: sample is a long game`, meta.end >= 3600, { end: meta.end, format: meta.format });
    // drag along the real timeline, then random jumps
    const box = await p.locator('[data-testid="timeline"]').boundingBox();
    await p.mouse.move(box.x + 2, box.y + box.height / 2);
    await p.mouse.down();
    for (let i = 0; i <= 40; i++) await p.mouse.move(box.x + 2 + ((box.width - 4) * i) / 40, box.y + box.height / 2);
    await p.mouse.up();
    const drag = await p.evaluate(() => ({ ...window.__replay.stats }));
    const jumps = await p.evaluate(() => {
      const r = window.__replay;
      const end = r.player.end;
      const t = [];
      for (let i = 0; i < 300; i++) {
        const tick = Math.floor(Math.random() * (end + 1));
        const t0 = performance.now();
        r.seek(tick);
        t.push(performance.now() - t0);
        if (r.player.tick !== tick) return { wrong: tick, got: r.player.tick };
      }
      t.sort((a, b) => a - b);
      return { n: t.length, median: t[t.length >> 1], p99: t[Math.floor(t.length * 0.99)], max: t[t.length - 1] };
    });
    // the kernel's part of a seek (keyframe, re-simulation, snapshot) does not depend on the
    // graphics hardware; with the frame drawn it does, like the frame rate
    const kernel = await p.evaluate(() => {
      const pl = window.__replay.player;
      const end = pl.end;
      const t = [];
      for (let i = 0; i < 300; i++) {
        const tick = Math.floor(Math.random() * (end + 1));
        const t0 = performance.now();
        pl.seek(tick);
        t.push(performance.now() - t0);
        if (pl.tick !== tick) return { wrong: tick, got: pl.tick };
      }
      t.sort((a, b) => a - b);
      return { n: t.length, median: t[t.length >> 1], p99: t[Math.floor(t.length * 0.99)], max: t[t.length - 1] };
    });
    check(`${theme} replay: kernel seeks within 50 ms`, !kernel.wrong && kernel.max <= 50, kernel);
    check(`${theme} replay: timeline drag responds within 50 ms`, drag.n > 10 && drag.max <= 50, drag, true);
    check(`${theme} replay: 300 random seeks within 50 ms, frame drawn`, !jumps.wrong && jumps.max <= 50, jumps, true);
    await p.click('[data-testid="verify"]');
    const verdict = await p.textContent('[data-testid="verdict"]');
    check(`${theme} replay: re-simulation matches every hash`, verdict.startsWith('通过'), verdict);
    await p.check('[data-testid="debug-toggle"]');
    await p.evaluate(() => window.__replay.seek(Math.floor(window.__replay.player.end * 0.4)));
    await sleep(200);
    await p.screenshot({ path: join(OUT, `${theme}-replay.png`) });
    // playback runs
    await p.click('#play-toggle');
    const t1 = await p.evaluate(() => window.__replay.player.tick);
    await sleep(1000);
    const t2 = await p.evaluate(() => window.__replay.player.tick);
    check(`${theme} replay: plays at about 60 tick/s`, t2 - t1 >= 50 && t2 - t1 <= 75, { ticks: t2 - t1 }, true);
    await p.close();
  }
}

// ---- phone width: no horizontal scroll on any page ----
if (ONLY.includes('phone')) {
  const phone = await browser.newContext({ viewport: { width: 375, height: 812 }, deviceScaleFactor: 2, isMobile: true, hasTouch: true });
  for (const theme of THEMES) {
    const p = await phone.newPage();
    p.on('pageerror', (e) => errors.push(`phone ${theme}: ${e.message}`));
    await p.addInitScript((t) => localStorage.setItem('rico-arena', JSON.stringify({ theme: t })), theme);
    for (const route of ['play', 'replay', 'league', 'training']) {
      await p.goto(at(route));
      await sleep(900);
      const w = await p.evaluate(() => ({ scroll: document.documentElement.scrollWidth, client: document.documentElement.clientWidth }));
      check(`${theme} phone ${route}: no horizontal scroll`, w.scroll <= w.client, w);
      await p.screenshot({ path: join(OUT, `${theme}-phone-${route}.png`) });
    }
    await p.close();
  }
  await phone.close();
}

if (!hasServer && (ONLY.includes('league') || ONLY.includes('training'))) console.log('skip league and training: no server');

const info = hasServer ? await (await fetch(`${BASE}/api/info`)).json() : null;
for (const theme of hasServer ? THEMES : []) {
  // ---- 联赛与排行榜: create a season in the page, wait for the ladder, open a game ----
  if (ONLY.includes('league')) {
    const p = await page(theme);
    await p.goto(at('league'));
    await p.waitForSelector('[data-bot="builtin"]', { timeout: 15000 });
    const name = `e2e-${theme}-${Date.now() % 100000}`;
    await p.fill('#season-name', name);
    for (const b of ['builtin', 'rust-basic', 'ts-basic', 'py-basic', 'duel-m3']) await p.check(`[data-bot="${b}"]`);
    await p.fill('#per-pair', '6');
    await p.fill('#ffa-games', '10');
    const t0 = Date.now();
    await p.click('#create-season');
    await waitFor(p, (n) => {
      const d = document.querySelector('[data-testid="season-detail"]');
      return d && d.textContent.includes(n) && d.querySelectorAll('[data-testid="ladder"] tbody tr').length === 5 && document.querySelectorAll('[data-testid="games"] tbody tr').length > 0;
    }, name, { timeout: 180000 });
    const rows = await p.$$eval('[data-testid="ladder"] tbody tr', (tr) => tr.map((r) => r.textContent));
    check(`${theme} league: create to ladder end to end`, rows.length === 5, { seconds: (Date.now() - t0) / 1000, top: rows[0] });
    const matrix = await p.$$eval('[data-testid="matrix"] td.cell', (td) => td.filter((t) => t.textContent.trim()).length);
    check(`${theme} league: head-to-head matrix filled`, matrix === 20, { cells: matrix });
    await p.screenshot({ path: join(OUT, `${theme}-league.png`), fullPage: true });
    // the server's season files verify like any league season
    await p.click('[data-testid="games"] tbody tr:first-child');
    await waitFor(p, () => window.__replay && window.__replay.player.meta, null, { timeout: 15000 });
    await p.click('[data-testid="verify"]');
    const verdict = await p.textContent('[data-testid="verdict"]');
    check(`${theme} league: a season game opens as a replay and verifies`, verdict.startsWith('通过'), verdict);
    await p.close();
  }

  // ---- 训练监控: a run directory whose log grows while the page watches ----
  if (ONLY.includes('training')) {
    const { mkdirSync: mk, writeFileSync: wf, appendFileSync: af } = await import('node:fs');
    const runDir = join(info.dataDir.replace(/^\\\\\?\\/, ''), 'runs', `e2e-${theme}`);
    mk(runDir, { recursive: true });
    const rec = (i) => JSON.stringify({ iter: i, time: i * 2.5, samples: i * 1048576, sps: 1800000 + (i % 7) * 10000, rollout_s: 0.3, update_s: 0.2, lr: 0.0006, pg: -0.01, vf: 0.02, ent: 1.2 - i / 1000, kl: 0.004, clip: 0.05, rounds: 900, vs_bot: [0.5 + i / 400, 300], ...(i % 10 === 0 ? { eval_bot: { win: 0.4 + i / 200, draw: 0.1, loss: 0.5 - i / 200, rounds: 512 } } : {}) });
    wf(join(runDir, 'log.jsonl'), Array.from({ length: 40 }, (_, i) => rec(i + 1)).join('\n') + '\n');
    wf(join(runDir, 'config.json'), JSON.stringify({ args: { mode: 'duel' } }));
    const p = await page(theme);
    await p.goto(at('training'));
    await p.waitForSelector('[data-testid="runs"]', { timeout: 15000 });
    await p.click(`[data-testid="runs"] button:has-text("e2e-${theme}")`);
    await waitFor(p, () => document.querySelector('[data-testid="iter"]')?.textContent === '40', null, { timeout: 15000 });
    const t0 = Date.now();
    af(join(runDir, 'log.jsonl'), [41, 42, 43].map(rec).join('\n') + '\n');
    await waitFor(p, () => document.querySelector('[data-testid="iter"]')?.textContent === '43', null, { timeout: 10000 }).catch(() => {});
    const iter = await p.textContent('[data-testid="iter"]');
    check(`${theme} training: new log lines show up live`, iter === '43', { iter, seconds: (Date.now() - t0) / 1000 });
    await sleep(500);
    await p.screenshot({ path: join(OUT, `${theme}-training.png`), fullPage: true });
    await p.close();
    const { rmSync } = await import('node:fs');
    rmSync(runDir, { recursive: true, force: true });
  }

  // ---- 真人对战 with bots on the local server (WebSocket, protocol v1) ----
  if (ONLY.includes('play')) {
    const p = await page(theme);
    await p.goto(at('play'));
    await waitFor(p, () => window.__game, null, { timeout: 15000 });
    await p.waitForSelector('select[data-seat="0"] option[value="server:py-basic"]', { state: 'attached', timeout: 15000 });
    await p.selectOption('#mode', 'duel');
    await p.selectOption('select[data-seat="0"]', 'server:rust-basic');
    await p.selectOption('select[data-seat="1"]', 'server:py-basic');
    await waitFor(p, () => window.__game.lastView && window.__game.lastView.cur.phase === 1, null, { timeout: 20000 });
    await sleep(500);
    await p.evaluate(() => { window.__game.waits.length = 0; window.__game.frameTimes.length = 0; });
    // ticks played over four seconds (a new round starts again from tick 0); a round's result
    // banner holds the game, so time under it does not count
    const s = await p.evaluate(async () => {
      const g = window.__game;
      // skips are counted over the same window as the reply times; a bot's cold start before
      // it (process launch, first calls) is reported separately as skipsTotal
      const skips0 = g.serverSkips;
      let last = g.lastView.cur.tick, ticks = 0, held = 0, prevT = performance.now();
      const t0 = prevT;
      while (performance.now() - t0 < 4000) {
        await new Promise((r) => setTimeout(r, 50));
        const v = g.lastView, now = performance.now();
        if (v.banner && v.banner.kind !== undefined && v.cur.phase !== 1) held += now - prevT;
        if (v.cur.tick > last) ticks += v.cur.tick - last;
        last = v.cur.tick;
        prevT = now;
      }
      const w = [...g.waits].sort((a, b) => a - b);
      return { ticks, seconds: (4000 - held) / 1000, decisions: w.length, p50: w[w.length >> 1], max: w[w.length - 1], skips: g.serverSkips.map((k, i) => k - skips0[i]), skipsTotal: g.serverSkips, fps: 1000 / (g.frameTimes.reduce((a, b) => a + b, 0) / g.frameTimes.length) };
    });
    const rate = s.ticks / s.seconds;
    check(`${theme} play: server bots play at full speed`, rate >= 55 && s.decisions > 100 && s.skips.every((k) => k <= 2), { tickRate: rate, ...s }, true);
    check(`${theme} play: server bots answer every decision`, s.decisions > 50 && s.skips.every((k) => k <= 2), s);
    await p.close();
  }
}

check('no page errors', errors.length === 0, errors.slice(0, 10));
writeFileSync(join(OUT, 'results.json'), JSON.stringify({ base: BASE, server: hasServer, results, errors }, null, 2));
await browser.close();
console.log(`${results.length - failed}/${results.length} checks passed`);
process.exit(failed ? 1 : 0);
