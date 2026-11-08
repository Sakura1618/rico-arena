// The sandbox a JavaScript / TypeScript bot runs in: a fresh V8 context per game, the
// prelude that owns the gas meter, the seeded Math.random and the gas clock. Used by the
// league worker (worker.mjs) and by the overhead benchmark (bench.mjs).
import { readFileSync } from 'node:fs';
import { stripTypeScriptTypes } from 'node:module';
import vm from 'node:vm';
import { instrument } from './instrument.mjs';
export { InstrumentError } from './instrument.mjs';
import { params, Phase, Mode, API_VERSION } from '../../sdk/ts/src/protocol.ts';

// Constants every bot can read as `rico` (a JSON string crosses into the context, so no
// host object does).
export const SDK_JSON = JSON.stringify({ apiVersion: API_VERSION, params, Phase, Mode });

/** Wall-clock limit for loading a bot (its top-level code runs here). Calls during a game
 * are limited by the host, which kills a worker that does not answer in time. */
export const CALL_TIMEOUT_MS = 2000;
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
  const __parse = JSON.parse, __freeze = Object.freeze;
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
  // The entry point is this script's completion value, held by the worker: it is never
  // stored anywhere bot code can reach (a global would be reachable as globalThis['_' + '_x']
  // and calling it again from inside a decision would refill the meter).
  // kind: 'start' | 'decide'; json: the message. Returns [status, used, move, turn, fire, special, log].
  return (kind, json, gas) => {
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
  };
})();
`;

const compiled = new Map(); // path + mode -> vm.Script
/** The bot at `path` wrapped in the prelude, metered (the league) or not (`metered:
 * false`, only for measuring the meter's overhead). Throws InstrumentError for syntax
 * errors and reserved names. */
export function compile(path, { metered = true } = {}) {
  const key = `${metered ? 'm' : 'u'}:${path}`;
  if (compiled.has(key)) return compiled.get(key);
  let source = readFileSync(path, 'utf8');
  if (/\.m?ts$/.test(path)) source = stripTypeScriptTypes(source, { mode: 'strip' });
  const script = new vm.Script(PRELUDE(metered ? instrument(source) : source), { filename: path });
  compiled.set(key, script);
  return script;
}

/** A fresh context running the bot for one game; returns its entry point
 * `(kind, json, gas) -> [status, used, move, turn, fire, special, log]`. */
export function load(path, opts, game, { metered = true } = {}) {
  const seed = bigintParts(BigInt.asUintN(64, game.seed));
  const ctx = vm.createContext({}, { codeGeneration: { strings: false, wasm: false }, microtaskMode: 'afterEvaluate' });
  ctx.__boot = { gasStart: opts.gasStart, gasPerMs: opts.gasPerMs, seedLo: seed.lo, seedHi: seed.hi, sdk: SDK_JSON };
  return compile(path, { metered }).runInContext(ctx, { timeout: CALL_TIMEOUT_MS });
}


function bigintParts(v) {
  return { lo: Number(v & 0xffffffffn), hi: Number((v >> 32n) & 0xffffffffn) };
}

export function plain(obj) {
  // u64 fields become strings: JSON has no 64-bit integers.
  return JSON.stringify(obj, (_k, v) => (typeof v === 'bigint' ? v.toString() : v));
}
