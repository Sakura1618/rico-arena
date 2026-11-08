import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readStart, writeStart, START_SIZE, readState, writeState, STATE_SIZE, Phase } from '../../../sdk/ts/src/protocol.ts';

const WORKER = join(dirname(fileURLToPath(import.meta.url)), '..', 'worker.mjs');
const dir = mkdtempSync(join(tmpdir(), 'rico-js-'));
let fileNo = 0;
const botFile = (source, ext = 'js') => {
  const p = join(dir, `bot${fileNo++}.${ext}`);
  writeFileSync(p, source);
  return p;
};

class Worker {
  constructor() {
    this.proc = spawn(process.execPath, [WORKER], { stdio: ['pipe', 'pipe', 'inherit'] });
    this.buf = Buffer.alloc(0);
    this.waiting = [];
    this.proc.stdout.on('data', (d) => {
      this.buf = Buffer.concat([this.buf, d]);
      while (this.buf.length >= 12) {
        const len = this.buf.readUInt32LE(0);
        if (this.buf.length < 12 + len) break;
        const body = this.buf.subarray(12, 12 + len);
        this.buf = this.buf.subarray(12 + len);
        this.waiting.shift()(body);
      }
    });
  }
  send(kind, slot, payload) {
    const head = Buffer.alloc(12);
    head.writeUInt32LE(payload.length, 0);
    head.writeUInt32LE(kind, 4);
    head.writeUInt32LE(slot, 8);
    this.proc.stdin.write(Buffer.concat([head, payload]));
    if (kind === 23) return Promise.resolve(null);
    return new Promise((resolve) => this.waiting.push((b) => resolve(parse(b))));
  }
  close() { this.proc.stdin.end(); }
}

function parse(b) {
  const errLen = b.readUInt32LE(20), logLen = b.readUInt32LE(24);
  return {
    status: b.readUInt8(0),
    used: Number(b.readBigUInt64LE(4)),
    action: { move: b.readInt16LE(12), turn: b.readInt16LE(14), fire: b.readUInt8(16), special: b.readUInt8(17) },
    error: b.subarray(28, 28 + errLen).toString(),
    log: b.subarray(28 + errLen, 28 + errLen + logLen).toString(),
  };
}

function startBytes(seed = 42n) {
  const v = new DataView(new ArrayBuffer(START_SIZE));
  const s = readStart(v);
  Object.assign(s, { apiVersion: 1, seed, mode: 0, players: 2, seat: 1, side: 1, cols: 6, rows: 4 });
  writeStart(v, s);
  return Buffer.from(v.buffer);
}

function stateBytes(tick = 200) {
  const v = new DataView(new ArrayBuffer(STATE_SIZE));
  const s = readState(v);
  Object.assign(s, { tick, phase: Phase.PLAYING, players: 2, bulletCount: 1 });
  s.tanks[0].x = 123; s.tanks[1].alive = 1; s.bullets[0].vx = 31457;
  writeState(v, s);
  return Buffer.from(v.buffer);
}

const OPEN = 20, START = 1, STATE = 2, CLOSE = 23;
const open = (w, slot, path, gasDecide = 100000) =>
  w.send(OPEN, slot, Buffer.from(JSON.stringify({ path, gasStart: 1e7, gasDecide, gasPerMs: 1e5 })));

test('a bot starts, decides, logs, and sees the trimmed state', async () => {
  const w = new Worker();
  const path = botFile(`
    let me = -1;
    function start(game) { me = game.seat; log('seat ' + game.seat + ' map ' + game.cols + 'x' + game.rows); }
    function decide(s) {
      return { move: s.tanks.length * 100 + me, turn: s.bullets[0].vx > 0 ? -512 : 512, fire: s.tick % 2 === 0 };
    }`);
  assert.equal((await open(w, 1, path)).status, 0);
  const st = await w.send(START, 1, startBytes());
  assert.equal(st.status, 0);
  assert.equal(st.log, 'seat 1 map 6x4\n');
  const r = await w.send(STATE, 1, stateBytes());
  assert.deepEqual([r.status, r.action.move, r.action.turn, r.action.fire], [0, 201, -512, 1]);
  assert.ok(r.used > 0);
  w.close();
});

test('running out of gas skips the decision, and catch or finally cannot keep it running', async () => {
  const w = new Worker();
  const bots = [
    'function decide(s) { if (s.tick % 2) { for (;;) {} } return { move: 7 }; }',
    'function decide(s) { if (s.tick % 2) { try { for (;;) {} } catch (e) {} } return { move: 7 }; }',
    'function decide(s) { if (s.tick % 2) { try { while (true) {} } finally { return { move: 9 }; } } return { move: 7 }; }',
    'function spin(n) { return spin(n + 1) + 1; } function decide(s) { if (s.tick % 2) { try { spin(0); } catch (e) {} } return { move: 7 }; }',
  ];
  for (const [i, src] of bots.entries()) {
    await open(w, 10 + i, botFile(src), 50000);
    await w.send(START, 10 + i, startBytes());
    const out = await w.send(STATE, 10 + i, stateBytes(201));
    assert.equal(out.status, 1, `bot ${i}: ${out.error}`);
    assert.equal(out.used, 50000);
    const next = await w.send(STATE, 10 + i, stateBytes(202));
    assert.deepEqual([next.status, next.action.move], [0, 7], `bot ${i} recovers`);
  }
  w.close();
});

test('code generation, escapes, reserved names and missing decide are faults', async () => {
  const w = new Worker();
  const cases = [
    ['function decide() { return eval("({ move: 1 })"); }', /EvalError|Code generation/],
    ['function decide(s) { return s.constructor.constructor("return process")(); }', /EvalError|Code generation/],
    // The global's own constructor chain: host-realm under a contextified global (M4 review).
    ['function decide() { return globalThis.constructor.constructor("return process")(); }', /EvalError|Code generation/],
    ['function decide() { return constructor.constructor("return process")(); }', /EvalError|Code generation/],
    ['const g = this; function decide() { return g.constructor.constructor("return process")(); }', /EvalError|Code generation/],
    ['function decide() { return { move: globalThis.constructor === Object ? 3 : 1 }; }', null],
    ['function decide() { import("node:fs"); return {}; }', /import\(\) is not supported/],
    ['function decide() { const p = globalThis.process; return { move: p ? 1 : 0 }; }', null],
    ['function decide() { return { move: typeof require === "undefined" ? 3 : 1 }; }', null],
    ['const __gas = 1e15; function decide() { return {}; }', /reserved/],
    ['function decide() { throw new Error("boom"); }', /boom/],
    ['function start() {}', /no decide/],
  ];
  for (const [i, [src, want]] of cases.entries()) {
    const slot = 30 + i;
    const opened = await open(w, slot, botFile(src));
    if (opened.status !== 0) { assert.match(opened.error, want); continue; }
    await w.send(START, slot, startBytes());
    const r = await w.send(STATE, slot, stateBytes());
    if (want) { assert.equal(r.status, 2, src); assert.match(r.error, want); }
    else assert.ok(r.status === 0 && r.action.move !== 1, `${src}: ${JSON.stringify(r)}`);
  }
  w.close();
});

test('no runtime name is reachable from bot code by a computed property', async () => {
  const w = new Worker();
  const path = botFile(`
    function decide() {
      const names = Object.getOwnPropertyNames(globalThis).filter((k) => k.startsWith('_' + '_'));
      log(names.join(','));
      const entry = globalThis['_' + '_rico'];
      return { move: names.length * 10 + (entry === undefined ? 1 : 2) };
    }`);
  await open(w, 1, path, 50000);
  await w.send(START, 1, startBytes());
  const r = await w.send(STATE, 1, stateBytes());
  assert.deepEqual([r.status, r.action.move], [0, 1], r.log);
  w.close();
});

test('gas, the virtual clock and Math.random are deterministic', async () => {
  const src = `
    let t0 = 0;
    function start() { t0 = Date.now(); }
    function decide(s) {
      const end = performance.now() + 0.2; let n = 0;
      while (performance.now() < end) n++;
      return { move: Math.min(n, 1024), turn: Math.floor(Math.random() * 1000), fire: performance.now() >= 0.2 && Date.now() >= t0 };
    }`;
  const runs = [];
  for (let k = 0; k < 2; k++) {
    const w = new Worker();
    await open(w, 1, botFile(src), 1e6);
    await w.send(START, 1, startBytes(99n));
    const a = await w.send(STATE, 1, stateBytes());
    const b = await w.send(STATE, 1, stateBytes(202));
    runs.push([a.used, a.action, b.used, b.action]);
    w.close();
  }
  assert.deepEqual(runs[0], runs[1]);
  assert.ok(runs[0][1].move > 0 && runs[0][1].fire === 1, JSON.stringify(runs[0]));
});

test('no real clock, host zone, host locale or collector timing is observable', async () => {
  const w = new Worker();
  const path = botFile(`
    function decide() {
      const t = Date.now();
      const checks = [
        Object.getPrototypeOf(Date) === Function.prototype,
        Date.prototype.constructor === Date && new Date().constructor === Date,
        new (Date.prototype.constructor)().getTime() === t,
        new Date() instanceof Date && Date.length === 7 && Date.name === 'Date',
        Math.abs(new Date(Date()).getTime() - t) < 1000,
        new Date(0).getHours() === 0 && new Date(0).getTimezoneOffset() === 0,
        String(new Date(0)) === 'Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)',
        new Date(0).toLocaleString() === '1/1/1970, 12:00:00 AM',
        (1234.5).toLocaleString() === '1,234.5' && 'a'.localeCompare('b') === -1,
        typeof Intl === 'undefined' && typeof WeakRef === 'undefined',
        typeof FinalizationRegistry === 'undefined' && typeof Atomics.wait === 'undefined',
        Math.abs(t - Date.UTC(2026, 0, 1)) < 1000,
      ];
      log(checks.map(Number).join(''));
      return { move: checks.every(Boolean) ? 5 : 1 };
    }`);
  await open(w, 1, path, 1e6);
  await w.send(START, 1, startBytes());
  const r = await w.send(STATE, 1, stateBytes());
  assert.deepEqual([r.status, r.action.move], [0, 5], r.error + r.log);
  w.close();
});

test('stack traces show only the bot frames, by bot line', async () => {
  const w = new Worker();
  const path = botFile(`function helper() {
  return new Error('here').stack;
}
function decide() {
  try { Error.prepareStackTrace = () => 'mine'; } catch (e) { log('fixed'); }
  throw new TypeError('boom');
}`);
  await open(w, 1, path, 1e6);
  await w.send(START, 1, startBytes());
  const r = await w.send(STATE, 1, stateBytes());
  assert.equal(r.status, 2);
  // The fixed formatter cannot be replaced (the assignment threw and was caught).
  assert.equal(r.error, 'TypeError: boom\n    at decide (bot:6)');
  w.close();
  const w2 = new Worker();
  const p2 = botFile(`function helper() {
  return new Error('here').stack;
}
function decide() {
  log(helper());
  return {};
}`);
  await open(w2, 1, p2, 1e6);
  await w2.send(START, 1, startBytes());
  const r2 = await w2.send(STATE, 1, stateBytes());
  assert.equal(r2.log, 'Error: here\n    at helper (bot:2)\n    at decide (bot:5)\n');
  w2.close();
});

test('work queued at load gets no gas, and an unhandled rejection does not kill the worker', async () => {
  const w = new Worker();
  const path = botFile(`
    let n = 0;
    Promise.resolve().then(() => { for (;;) n++; });
    function decide(s) {
      Promise.reject(new Error('ignored'));
      return { move: n === 0 ? 4 : 1 };
    }`);
  await open(w, 1, path, 1e6);
  await w.send(START, 1, startBytes());
  const a = await w.send(STATE, 1, stateBytes());
  const b = await w.send(STATE, 1, stateBytes(202));
  assert.deepEqual([a.status, a.action.move, b.status, b.action.move], [0, 4, 0, 4], a.error);
  w.close();
});

test('TypeScript bots have their types stripped', async () => {
  const w = new Worker();
  const path = botFile(`
    interface Act { move: number; turn: number; fire: boolean }
    function decide(s: { tick: number }): Act { const m: number = 512; return { move: m, turn: -m, fire: false }; }`, 'ts');
  assert.equal((await open(w, 1, path)).status, 0);
  await w.send(START, 1, startBytes());
  const r = await w.send(STATE, 1, stateBytes());
  assert.deepEqual([r.status, r.action.move, r.action.turn], [0, 512, -512]);
  await w.send(CLOSE, 1, Buffer.alloc(0));
  w.close();
});
