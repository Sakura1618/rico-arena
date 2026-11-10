// The sandbox a JavaScript / TypeScript bot runs in: a fresh V8 context per game, the
// prelude that owns the gas meter, the seeded Math.random and the gas clock. Used by the
// league worker (worker.mjs) and by the overhead benchmark (bench.mjs).
//
// Everything a bot can observe is a function of its code, the game and the gas it spends,
// on any machine with the same Node/V8: no real clock, no host time zone or locale, no
// garbage-collector timing, no host paths in stack traces. Two known limits: work inside
// built-in functions is not metered (the host's wall-clock limit is the backstop), and the
// depth at which deep recursion overflows the stack depends on the JIT.
import { readFileSync } from 'node:fs';
import { stripTypeScriptTypes } from 'node:module';
import vm from 'node:vm';
import { instrument } from './instrument.mjs';
export { InstrumentError } from './instrument.mjs';
import { params, Phase, Mode, API_VERSION } from '../../sdk/ts/src/protocol.ts';

// Local-time Date methods and Date.parse of local strings answer in UTC whatever the host's
// zone. Node re-reads TZ when it is assigned, on every platform.
process.env.TZ = 'UTC';

// Constants every bot can read as `rico` (a JSON string crosses into the context, so no
// host object does).
export const SDK_JSON = JSON.stringify({ apiVersion: API_VERSION, params, Phase, Mode });

/** Wall-clock limit for loading a bot (its top-level code runs here). Calls during a game
 * are limited by the host, which kills a worker that does not answer in time. */
export const CALL_TIMEOUT_MS = 2000;
const LOG_LIMIT = 64 * 1024;

// Runs inside the context, before any bot code: captures the built-ins the runtime needs,
// then evaluates the metered bot inside a closure that owns the meter.
const PRELUDE = (bot, botLines) => `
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
  const __apply = Reflect.apply, __construct = Reflect.construct;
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
  const __T0 = 1767225600000; // fixed epoch: 2026-01-01T00:00:00Z
  const __now = () => __T0 + __floor(__clock());
  // Date reads the gas clock. It is a plain function sharing the real prototype, not a
  // subclass: a subclass keeps the real Date as its [[Prototype]], and that one's now() is
  // the wall clock. The real constructor stays in this closure.
  const __RealDate = Date, __DateProto = Date.prototype;
  const __method = (proto, name, make) => {
    const f = proto[name];
    const w = { [name](...a) { return make(f, this, a); } }[name];
    __define(w, 'length', { value: f.length });
    __define(proto, name, { value: w, writable: true, configurable: true, enumerable: false });
  };
  // With TZ=UTC only the zone's display name, in the host's language, is left to fix.
  for (const name of ['toString', 'toTimeString']) {
    __method(__DateProto, name, (f, self, a) => {
      const s = __apply(f, self, a);
      const at = s.indexOf(' (');
      return at < 0 ? s : s.slice(0, at) + ' (Coordinated Universal Time)';
    });
  }
  const __dateString = __DateProto.toString;
  const __Date = function Date(...a) {
    if (new.target === undefined) return __apply(__dateString, __construct(__RealDate, [__now()]), []);
    return __construct(__RealDate, a.length ? a : [__now()], new.target);
  };
  __define(__Date, 'length', { value: 7 });
  __define(__Date, 'prototype', { value: __DateProto, writable: false });
  __define(__DateProto, 'constructor', { value: __Date, writable: true, configurable: true, enumerable: false });
  for (const [name, value] of [['now', () => __now()], ['UTC', __RealDate.UTC], ['parse', __RealDate.parse]]) {
    __define(__Date, name, { value, writable: true, configurable: true, enumerable: false });
  }
  globalThis.Date = __Date;
  globalThis.performance = __freeze({ now: () => __clock() });
  // Locale-sensitive methods default to en-US instead of the host's language. Intl is
  // removed (its formatters read the real clock when given no date); so are WeakRef and
  // FinalizationRegistry (garbage-collector timing) and Atomics.wait (blocks real time).
  const __LOCALE = 'en-US';
  const __localized = (proto, name, at) => __method(proto, name, (f, self, a) => {
    if (a[at] === undefined) a[at] = __LOCALE;
    return __apply(f, self, a);
  });
  for (const name of ['toLocaleString', 'toLocaleDateString', 'toLocaleTimeString']) __localized(__DateProto, name, 0);
  __localized(Number.prototype, 'toLocaleString', 0);
  __localized(BigInt.prototype, 'toLocaleString', 0);
  __localized(String.prototype, 'localeCompare', 1);
  __localized(String.prototype, 'toLocaleUpperCase', 0);
  __localized(String.prototype, 'toLocaleLowerCase', 0);
  delete globalThis.Intl;
  delete globalThis.WeakRef;
  delete globalThis.FinalizationRegistry;
  delete Atomics.wait;
  delete Atomics.waitAsync;
  // Stack traces list only the bot's own frames, as "at name (bot:line)": host frames
  // carry paths and differ from machine to machine. Fixed, so a bot cannot replace it.
  __define(Error, 'prepareStackTrace', {
    value: (e, sites) => {
      let s;
      try { s = __String(e); } catch (_) { s = 'Error'; }
      for (let i = 0; i < sites.length; i++) {
        const c = sites[i], line = c.getLineNumber();
        if (c.getFileName() !== 'bot' || !(line >= 1 && line <= ${botLines})) continue;
        s += '\\n    at ' + (c.getFunctionName() || '<anonymous>') + ' (bot:' + line + ')';
      }
      return s;
    },
    writable: false, configurable: false, enumerable: false,
  });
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
  // Work the top-level code queued (promise callbacks) runs after this script, outside any
  // call: with the meter empty, it stops at its first function entry.
  __gas = -1;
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

// Lines of the prelude before the bot's first line.
const PRELUDE_LINES = PRELUDE('@BOT@', 0).split('@BOT@')[0].split('\n').length - 1;

const compiled = new Map(); // path + mode -> vm.Script
/** The bot at `path` wrapped in the prelude, metered (the league) or not (`metered:
 * false`, only for measuring the meter's overhead). `source`, when given, is the file's
 * text (the league worker gets it from the host and reads no files); `path` still names
 * the bot and tells TypeScript from JavaScript. Throws InstrumentError for syntax errors
 * and reserved names. */
export function compile(path, { metered = true, source = undefined } = {}) {
  const key = `${metered ? 'm' : 'u'}:${path}:${source ?? ''}`;
  if (compiled.has(key)) return compiled.get(key);
  if (source === undefined) source = readFileSync(path, 'utf8');
  if (/\.m?ts$/.test(path)) source = stripTypeScriptTypes(source, { mode: 'strip' });
  const lines = source.split('\n').length;
  // Stack traces name the file "bot" and count lines from the bot's first line: the prelude
  // and the instrumentation's first line come before it.
  const lineOffset = -(PRELUDE_LINES + (metered ? 1 : 0));
  const script = new vm.Script(PRELUDE(metered ? instrument(source) : source, lines), { filename: 'bot', lineOffset });
  compiled.set(key, script);
  return script;
}

/** A fresh context running the bot for one game; returns its entry point
 * `(kind, json, gas) -> [status, used, move, turn, fire, special, log]`.
 *
 * The context's global is an ordinary object of the bot's own realm (`DONT_CONTEXTIFY`).
 * This is the sandbox boundary, not only a speed-up: a contextified global (`createContext({})`)
 * is backed by a host-realm object, so `globalThis.constructor.constructor` is the host's
 * Function, which the context's code-generation ban does not cover, and
 * `...constructor('return process')()` reaches the host process (M4 review; a test guards
 * it). It is also about 25 times faster per global lookup (85-105 ns against 3.6 ns through
 * Node's interceptors), with the same gas. */
export function load(path, opts, game, { metered = true, source = undefined } = {}) {
  const seed = bigintParts(BigInt.asUintN(64, game.seed));
  const ctx = vm.createContext(vm.constants.DONT_CONTEXTIFY, { codeGeneration: { strings: false, wasm: false }, microtaskMode: 'afterEvaluate' });
  ctx.__boot = { gasStart: opts.gasStart, gasPerMs: opts.gasPerMs, seedLo: seed.lo, seedHi: seed.hi, sdk: SDK_JSON };
  return compile(path, { metered, source }).runInContext(ctx, { timeout: CALL_TIMEOUT_MS });
}


function bigintParts(v) {
  return { lo: Number(v & 0xffffffffn), hi: Number((v >> 32n) & 0xffffffffn) };
}

export function plain(obj) {
  // u64 fields become strings: JSON has no 64-bit integers.
  return JSON.stringify(obj, (_k, v) => (typeof v === 'bigint' ? v.toString() : v));
}
