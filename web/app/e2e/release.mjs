// M7 acceptance: one whole game, start to finish, on a server started from the installed
// package (decision 0009). The server runs in a clean environment (no Rust, Node or Python
// visible to it); this script is the user at the browser.
//
//   node e2e/release.mjs --base http://127.0.0.1:8770 [--manifest <package>/rico-arena.json]
//                        [--out e2e/out-release] [--wait 60]
//
// 1. The server answers; /api/info matches the package manifest (version, kernel, rules).
// 2. The web app loads; a human (the keyboard) plays one 1v1 round against the built-in bot
//    until it ends; the round's replay is saved on the server.
// 3. The saved replay, fetched back from the server, re-simulates with every hash matching.
// 4. A small season (built-in bot, M6 policy, Rust and C++ baselines) runs to a ladder; one
//    of its games opens as a replay and verifies.
// 5. The training page shows; 6. no page errors. Exit code 1 when any check fails.
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { chromium } from 'playwright-core';

const arg = (name, dflt) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : dflt;
};
const BASE = arg('--base', 'http://127.0.0.1:8770');
const OUT = arg('--out', 'e2e/out-release');
const MANIFEST = arg('--manifest', null);
const WAIT_S = Number(arg('--wait', '60'));
mkdirSync(OUT, { recursive: true });

const results = [];
let failed = 0;
function check(name, ok, detail) {
  results.push({ name, ok: !!ok, detail });
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${detail !== undefined ? ` — ${typeof detail === 'string' ? detail : JSON.stringify(detail)}` : ''}`);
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
const getJson = async (path) => {
  const r = await fetch(`${BASE}${path}`);
  if (!r.ok) throw new Error(`${path}: HTTP ${r.status}`);
  return r.json();
};
function finish() {
  writeFileSync(join(OUT, 'results.json'), JSON.stringify({ base: BASE, failed, results }, null, 2));
  console.log(failed ? `${failed} check(s) failed` : 'all checks passed');
  process.exit(failed ? 1 : 0);
}

// ---- 1. the server -----------------------------------------------------------------------------
const t0 = Date.now();
let info = null;
while (Date.now() - t0 < WAIT_S * 1000) {
  info = await getJson('/api/info').catch(() => null);
  if (info) break;
  await sleep(250);
}
check('server answers', !!info, { waitedSeconds: (Date.now() - t0) / 1000 });
if (!info) finish();
const manifest = MANIFEST ? JSON.parse(readFileSync(MANIFEST, 'utf8')) : info.package;
check('runs from the installed package', !!info.package, info.package);
check('package, program, kernel and rules agree', !!manifest && info.version === manifest.version && info.kernel === manifest.kernel && info.rules === manifest.rules && info.api === manifest.api, {
  server: { version: info.version, kernel: info.kernel, rules: info.rules, api: info.api },
  manifest: manifest && { version: manifest.version, kernel: manifest.kernel, rules: manifest.rules, api: manifest.api },
});
const bots = await getJson('/api/bots');
const have = (id) => bots.find((b) => b.id === id && b.available !== false);
const needed = ['builtin', 'duel-m6', 'rust-basic', 'cpp-basic'];
check('bundled bots are there and runnable', needed.every(have), bots.map((b) => `${b.id}${b.available === false ? ' (unavailable)' : ''}`));
check('missing runtimes are reported, not fatal', !!info.runtimes, info.runtimes);
const replaysBefore = new Set((await getJson('/api/replays')).map((r) => r.name));

// ---- 2. one round in the browser ---------------------------------------------------------------
const browser = await chromium.launch({
  channel: 'chrome',
  headless: true,
  args: ['--autoplay-policy=no-user-gesture-required', '--disable-renderer-backgrounding', '--disable-background-timer-throttling'],
});
const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
const errors = [];
async function page() {
  const p = await context.newPage();
  p.on('pageerror', (e) => errors.push(e.message));
  p.on('console', (m) => {
    if (m.type() === 'error' && !/Failed to load resource|WebSocket/.test(m.text())) errors.push(m.text());
  });
  return p;
}

const play = await page();
await play.goto(`${BASE}/#play`);
await waitFor(play, () => window.__game, null, { timeout: 30000 });
await play.selectOption('#mode', 'duel');
await play.selectOption('select[data-seat="0"]', 'p1');
await play.selectOption('select[data-seat="1"]', 'builtin');
await waitFor(play, () => window.__game.lastView && window.__game.lastView.cur.phase === 1 && window.__game.lastView.cur.players === 2, null, { timeout: 15000 });
check('web app loads and a 1v1 round starts (keyboard vs built-in bot)', true);
// the keyboard goes to the page, not to a focused menu (letters would pick menu options)
await play.evaluate(() => document.activeElement && document.activeElement.blur());
const tRound = Date.now();
const keys = ['KeyA', 'KeyD'];
let roundOver = false;
for (let i = 0; i < 400 && !roundOver; i++) {
  // drive forward, turn one way or the other, keep firing
  const turn = keys[i % 2];
  await play.keyboard.down('KeyW');
  await play.keyboard.down('Space');
  await play.keyboard.down(turn);
  await sleep(150 + (i % 3) * 100);
  await play.keyboard.up(turn);
  await play.keyboard.up('Space');
  await sleep(50);
  roundOver = (await play.locator('[data-testid="session-replays"] .item').count()) > 0;
}
await play.keyboard.up('KeyW');
const round = await play.locator('[data-testid="session-replays"] .item').first().textContent().catch(() => null);
check('the round is played to its end', roundOver, { seconds: (Date.now() - tRound) / 1000, round });
await play.screenshot({ path: join(OUT, 'play.png') });

// the page saves every round on the server
let saved = null;
for (let i = 0; i < 40 && !saved; i++) {
  saved = (await getJson('/api/replays')).find((r) => !replaysBefore.has(r.name)) ?? null;
  if (!saved) await sleep(250);
}
check("the round's replay is saved on the server", !!saved && saved.size > 0, saved);
await play.close();

// ---- 3. the saved replay, from the server, re-simulated ----------------------------------------
if (saved) {
  const rp = await page();
  await rp.goto(`${BASE}/#replay`);
  await waitFor(rp, () => window.__replay, null, { timeout: 15000 });
  const item = rp.locator('.item', { has: rp.locator(`span[title="${saved.name}"]`) });
  await item.waitFor({ timeout: 15000 });
  await item.locator('button').click();
  await waitFor(rp, () => window.__replay.player && window.__replay.player.meta, null, { timeout: 15000 });
  const meta = await rp.evaluate(() => ({ end: window.__replay.player.meta.end, format: window.__replay.player.meta.format }));
  await rp.click('[data-testid="verify"]');
  await rp.waitForSelector('[data-testid="verdict"]', { timeout: 30000 });
  const verdict = await rp.textContent('[data-testid="verdict"]');
  check('the saved replay re-simulates, every hash matching', verdict.startsWith('通过'), { verdict, ...meta });
  await rp.screenshot({ path: join(OUT, 'replay.png') });
  await rp.close();
}

// ---- 4. a small season to a ladder -------------------------------------------------------------
{
  const lp = await page();
  await lp.goto(`${BASE}/#league`);
  await lp.waitForSelector('[data-bot="builtin"]', { timeout: 15000 });
  const name = `release-${Date.now() % 100000}`;
  await lp.fill('#season-name', name);
  for (const b of needed) await lp.check(`[data-bot="${b}"]`);
  await lp.fill('#per-pair', '4');
  await lp.fill('#ffa-games', '4');
  const ts = Date.now();
  await lp.click('#create-season');
  const done = await waitFor(lp, 
      (n) => {
        const d = document.querySelector('[data-testid="season-detail"]');
        return d && d.textContent.includes(n) && d.querySelectorAll('[data-testid="ladder"] tbody tr').length === 4 && document.querySelectorAll('[data-testid="games"] tbody tr').length > 0;
      },
      name,
      { timeout: 300000 },
    )
    .then(() => true)
    .catch(() => false);
  const rows = await lp.$$eval('[data-testid="ladder"] tbody tr', (tr) => tr.map((r) => r.textContent.replace(/\s+/g, ' ').trim()));
  check('a season (built-in, duel-m6, Rust and C++ baselines) runs to a ladder', done && rows.length === 4, { seconds: (Date.now() - ts) / 1000, ladder: rows });
  await lp.screenshot({ path: join(OUT, 'league.png'), fullPage: true });
  if (done) {
    await lp.click('[data-testid="games"] tbody tr:first-child');
    await waitFor(lp, () => window.__replay && window.__replay.player && window.__replay.player.meta, null, { timeout: 15000 });
    await lp.click('[data-testid="verify"]');
    await lp.waitForSelector('[data-testid="verdict"]', { timeout: 30000 });
    const verdict = await lp.textContent('[data-testid="verdict"]');
    check('a season game opens as a replay and verifies', verdict.startsWith('通过'), verdict);
  }
  await lp.close();
}

// ---- 5. the training page ----------------------------------------------------------------------
{
  const tp = await page();
  await tp.goto(`${BASE}/#training`);
  // a clean machine has no training runs: the page says where it looked
  await tp.waitForSelector('[data-testid="runs"], [data-testid="no-runs"]', { timeout: 15000 });
  await tp.waitForLoadState('networkidle'); // the list of runs arrives after the first draw
  check('the training page shows', true, (await tp.locator('[data-testid="runs"]').count()) ? 'training runs listed' : 'no training runs on this machine');
  await tp.screenshot({ path: join(OUT, 'training.png'), fullPage: true });
  await tp.close();
}

await browser.close();
check('no page errors', errors.length === 0, errors.slice(0, 10));
finish();
