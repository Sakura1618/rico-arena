// JavaScript / TypeScript bot worker. One process serves one league thread; every bot in a
// game gets a slot with its own fresh V8 context, so no state survives between games.
//
// Host -> worker frames: u32 payload length | u32 kind | u32 slot | payload.
//   OPEN  (20): JSON {path, gasStart, gasDecide, gasPerMs}  -> RESULT
//   START  (1): Start message bytes                         -> RESULT
//   STATE  (2): State message bytes                         -> RESULT (with the action)
//   CLOSE (23): no payload                                  -> no reply
// Worker -> host: RESULT (22), payload:
//   status u8 (0 ok, 1 out of gas, 2 fault) | 3 pad | used gas u64 | action 8 bytes
//   | error length u32 | log length u32 | error UTF-8 | log UTF-8
//
// A bot is a script (TypeScript types allowed) defining `decide(state)` and optionally
// `start(game)`; `log(text)` leaves diagnostic text. Inside the context: no require, no
// process, no eval or new Function, `Date.now()` and `performance.now()` advance with the
// gas spent, and `Math.random()` is seeded from the game.
import { readFileSync } from 'node:fs';
import { stripTypeScriptTypes } from 'node:module';
import vm from 'node:vm';
import { instrument, InstrumentError } from './instrument.mjs';
import { readStart, readState, params, Phase, Mode, API_VERSION } from '../../sdk/ts/src/protocol.ts';

// Constants every bot can read as `rico` (a JSON string crosses into the context, so no
// host object does).
const SDK_JSON = JSON.stringify({ apiVersion: API_VERSION, params, Phase, Mode });

const OPEN = 20, START = 1, STATE = 2, RESULT = 22, CLOSE = 23;
const OK = 0, OUT_OF_GAS = 1, FAULT = 2;
/** Wall-clock limit for loading a bot (its top-level code runs here). Calls during a game
 * are limited by the host, which kills a worker that does not answer in time. */
const CALL_TIMEOUT_MS = 2000;
const LOG_LIMIT = 64 * 1024;

// Runs inside the context, before any bot code: captures the built-ins the runtime needs,
// then evaluates the metered bot inside a closure that owns the meter.
const PRELUDE = (bot) => `
(() => {
  'use strict';
  // Every name the runtime declares here starts with __, which bot source may not use, and
  // only primitives are taken from the host's boot object.
  const __gasStart = +globalThis.__boot.gasStart, __gasPerMs = +globalThis.__boot.gasPerMs;
  let __rs = (globalThis.__boot.seedLo ^ Math.imul(globalThis.__boot.seedHi, 0x9e3779b1)) >>> 0;
  const __sdk = '' + globalThis.__boot.sdk;
  delete globalThis.__boot;
  const __parse = JSON.parse, __freeze = Object.freeze, __define = Object.defineProperty;
  const __trunc = Math.trunc, __imul = Math.imul, __floor = Math.floor, __max = Math.max;
  const __String = String;
  const __OUT = __freeze({});
  let __gas = 0, __budget = 0, __spent = 0, __logText = '';
  const __out = () => { throw __OUT; };
  // Seeded PRNG (mulberry32).
  Math.random = () => {
    __rs = (__rs + 0x6d2b79f5) >>> 0;
    let t = __rs;
    t = __imul(t ^ (t >>> 15), t | 1);
    t ^= t + __imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  // The clock advances with gas spent in this game: time-boxed searches end at the same
  // point on every machine.
  const __clock = () => (__spent + (__budget - __gas)) / __gasPerMs;
  const __RealDate = Date;
  const __T0 = 1767225600000; // fixed epoch: 2026-01-01T00:00:00Z
  globalThis.Date = class extends __RealDate {
    constructor(...a) { if (a.length) super(...a); else super(__T0 + __floor(__clock())); }
    static now() { return __T0 + __floor(__clock()); }
  };
  globalThis.performance = __freeze({ now: () => __clock() });
  const __deepFreeze = (o) => { for (const k of Object.keys(o)) if (o[k] && typeof o[k] === 'object') __deepFreeze(o[k]); return __freeze(o); };
  globalThis.rico = __deepFreeze(__parse(__sdk));
  globalThis.log = (text) => {
    if (__logText.length < ${LOG_LIMIT}) __logText += __String(text).slice(0, 256) + '\\n';
  };
  const __run = (gas, f) => {
    __budget = gas; __gas = gas;
    try {
      const value = f();
      return [0, __budget - __gas, value];
    } catch (e) {
      if (e === __OUT) return [1, __budget, undefined];
      throw e;
    } finally {
      __spent += __budget - __max(__gas, 0);
    }
  };
  let __start, __decide;
  const __loaded = __run(__gasStart, () => {
${bot}
    return [typeof start === 'function' ? start : undefined, typeof decide === 'function' ? decide : undefined];
  });
  let __startUsed = __loaded[1];
  if (__loaded[0] === 0) [__start, __decide] = __loaded[2];
  const __num = (v) => { const n = +v; return n === n ? __trunc(n) : 0; };
  __define(globalThis, '__rico', { value: __freeze({
    // kind: 'start' | 'decide'; json: the message. Returns [status, used, move, turn, fire, special, log].
    call(kind, json, gas) {
      const msg = __parse(json);
      if (kind === 'start') {
        if (__loaded[0] !== 0) return [1, __startUsed, 0, 0, 0, 0, __logText];
        const r = __run(gas - __startUsed, () => (__start ? __start(msg) : undefined));
        const used = r[1] + __startUsed; __startUsed = 0;
        const out = __logText; __logText = '';
        return [r[0], used, 0, 0, 0, 0, out];
      }
      if (!__decide) throw new Error('the bot defines no decide(state) function');
      const r = __run(gas, () => {
        const a = __decide(msg) || {};
        return [__num(a.move), __num(a.turn), a.fire ? 1 : 0, a.special ? 1 : 0];
      });
      const out = __logText; __logText = '';
      const a = r[2] || [0, 0, 0, 0];
      return [r[0], r[1], a[0], a[1], a[2], a[3], out];
    },
  }), writable: false, configurable: false, enumerable: false });
})();
`;

const compiled = new Map(); // path -> vm.Script
function compile(path) {
  if (compiled.has(path)) return compiled.get(path);
  let source = readFileSync(path, 'utf8');
  if (/\.m?ts$/.test(path)) source = stripTypeScriptTypes(source, { mode: 'strip' });
  const script = new vm.Script(PRELUDE(instrument(source)), { filename: path });
  compiled.set(path, script);
  return script;
}

const slots = new Map(); // slot -> { ctx, opts, game }
const callScript = new vm.Script('__rico.call(__k, __j, __g)');

function bigintParts(v) {
  return { lo: Number(v & 0xffffffffn), hi: Number((v >> 32n) & 0xffffffffn) };
}

function plain(obj) {
  // u64 fields become strings: JSON has no 64-bit integers.
  return JSON.stringify(obj, (_k, v) => (typeof v === 'bigint' ? v.toString() : v));
}

function call(slot, kind, msg, gas) {
  const s = slots.get(slot);
  s.ctx.__k = kind; s.ctx.__j = plain(msg); s.ctx.__g = gas;
  // No per-call timeout here: a timed vm call costs a watchdog thread per call (about
  // 200 microseconds). The host enforces a wall-clock limit on every reply instead.
  return callScript.runInContext(s.ctx);
}

function result(status, used, action, error, log) {
  const err = Buffer.from(error || '', 'utf8');
  const lg = Buffer.from(log || '', 'utf8');
  const b = Buffer.alloc(28 + err.length + lg.length);
  b.writeUInt8(status, 0);
  b.writeBigUInt64LE(BigInt(Math.max(0, Math.round(used))), 4);
  if (action) {
    b.writeInt16LE(Math.max(-32768, Math.min(32767, action[0])), 12);
    b.writeInt16LE(Math.max(-32768, Math.min(32767, action[1])), 14);
    b.writeUInt8(action[2], 16);
    b.writeUInt8(action[3], 17);
  }
  b.writeUInt32LE(err.length, 20);
  b.writeUInt32LE(lg.length, 24);
  err.copy(b, 28);
  lg.copy(b, 28 + err.length);
  return b;
}

function handle(kind, slot, payload) {
  try {
    if (kind === OPEN) {
      const opts = JSON.parse(payload.toString('utf8'));
      compile(opts.path); // compile errors are reported here, before the game
      slots.set(slot, { opts, ctx: null });
      return result(OK, 0);
    }
    const s = slots.get(slot);
    if (!s) return result(FAULT, 0, null, `slot ${slot} is not open`);
    const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
    if (kind === START) {
      const game = readStart(view);
      const seed = bigintParts(BigInt.asUintN(64, game.seed));
      s.ctx = vm.createContext({}, { codeGeneration: { strings: false, wasm: false }, microtaskMode: 'afterEvaluate' });
      s.ctx.__boot = { gasStart: s.opts.gasStart, gasPerMs: s.opts.gasPerMs, seedLo: seed.lo, seedHi: seed.hi, sdk: SDK_JSON };
      compile(s.opts.path).runInContext(s.ctx, { timeout: CALL_TIMEOUT_MS });
      const r = call(slot, 'start', game, s.opts.gasStart);
      return result(r[0], r[1], null, '', r[6]);
    }
    if (kind === STATE) {
      if (!s.ctx) return result(FAULT, 0, null, 'state before start');
      const st = readState(view);
      st.tanks = st.tanks.slice(0, st.players);
      st.bullets = st.bullets.slice(0, st.bulletCount);
      const r = call(slot, 'decide', st, s.opts.gasDecide);
      return result(r[0], r[1], [r[2], r[3], r[4], r[5]], '', r[6]);
    }
    return result(FAULT, 0, null, `unknown request ${kind}`);
  } catch (e) {
    const what = e instanceof InstrumentError ? e.message : (e && e.stack) || String(e);
    return result(FAULT, 0, null, String(what).slice(0, 2000));
  }
}

// ---- framing over stdin / stdout -------------------------------------------------------------
let pending = Buffer.alloc(0);
process.stdin.on('data', (chunk) => {
  pending = pending.length ? Buffer.concat([pending, chunk]) : chunk;
  const out = [];
  while (pending.length >= 12) {
    const len = pending.readUInt32LE(0);
    if (pending.length < 12 + len) break;
    const kind = pending.readUInt32LE(4), slot = pending.readUInt32LE(8);
    const payload = Buffer.from(pending.subarray(12, 12 + len));
    pending = pending.subarray(12 + len);
    if (kind === CLOSE) { slots.delete(slot); continue; }
    const body = handle(kind, slot, payload);
    const head = Buffer.alloc(12);
    head.writeUInt32LE(body.length, 0);
    head.writeUInt32LE(RESULT, 4);
    head.writeUInt32LE(slot, 8);
    out.push(head, body);
  }
  if (out.length) process.stdout.write(Buffer.concat(out));
});
process.stdin.on('end', () => process.exit(0));
