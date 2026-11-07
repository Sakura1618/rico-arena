// Throwaway: measures gas metering overhead and checks that gas use is deterministic.
import { readFileSync } from 'node:fs';
import { createContext, Script } from 'node:vm';
import { performance } from 'node:perf_hooks';
import { instrument } from './instrument.mjs';

const HUGE = 1e15;
const source = readFileSync(new URL('./workload.js', import.meta.url), 'utf8');

function load(code) {
  const wrapped = `(function(module, exports, __api) { 'use strict';
    let __gas = ${HUGE}, __l = 0;
    const __out = () => { throw __api.OUT; };
    __api.spent = () => ${HUGE} - __gas;
    __api.refill = n => { __gas = n; };
    const performance = { now: () => (${HUGE} - __gas) * 1e-5 };
    ${code}
  })`;
  const context = createContext({ Math, Int32Array, Uint8Array });
  const api = { OUT: { budget: true } };
  const module = { exports: {} };
  new Script(wrapped).runInContext(context)(module, module.exports, api);
  return { update: module.exports.update.bind(module.exports), api };
}

const state = tick => ({ tick, x: 300 + tick % 50, y: 200, angle: tick * 0.01, ex: 900, ey: 400 });

function run(bot, decisions) {
  const actions = [];
  const start = performance.now();
  for (let i = 0; i < decisions; i++) actions.push(bot.update(state(i)));
  return { ms: performance.now() - start, actions };
}

const plain = load(source);
const metered = load(instrument(source));
for (let i = 0; i < 300; i++) { plain.update(state(i)); metered.update(state(i)); }

const N = 1500, rounds = 5, plainMs = [], meteredMs = [];
let reference;
for (let round = 0; round < rounds; round++) {
  const a = run(plain, N), b = run(metered, N);
  plainMs.push(a.ms); meteredMs.push(b.ms);
  reference = JSON.stringify(a.actions) === JSON.stringify(b.actions);
}
const median = list => [...list].sort((x, y) => x - y)[list.length >> 1];
const p = median(plainMs), m = median(meteredMs);
console.log(`same actions with and without metering: ${reference}`);
console.log(`plain   ${(p / N).toFixed(3)} ms per decision`);
console.log(`metered ${(m / N).toFixed(3)} ms per decision`);
console.log(`overhead ${((m / p - 1) * 100).toFixed(1)}%`);

// Gas must depend only on the inputs, not on the JIT state or the run.
const gasFor = bot => { const before = bot.api.spent(); bot.update(state(777)); return bot.api.spent() - before; };
const cold = load(instrument(source));
const first = gasFor(cold), warm = gasFor(metered), again = gasFor(metered);
console.log(`gas for one decision: cold ${first}, warm ${warm}, again ${again}, identical ${first === warm && warm === again}`);

// A budget stops the decision at the same point every time, and a swallowed throw cannot keep it alive.
const budget = Math.floor(first / 3);
const stopped = () => {
  const bot = load(instrument(source));
  bot.api.refill(budget);
  try { bot.update(state(777)); return 'finished'; } catch (error) { return error === bot.api.OUT ? `stopped, gas now ${bot.api.spent() - (HUGE - budget)}` : String(error); }
};
console.log(`budget ${budget}: ${stopped()} / ${stopped()}`);

const swallow = load(instrument(`module.exports = { update() { let n = 0; for (;;) { try { for (;;) n++; } catch (e) { n++; } } } };`));
swallow.api.refill(100000);
try { swallow.update(); console.log('swallow: escaped'); } catch (error) { console.log(`swallowing the budget error still stops the bot: ${error === swallow.api.OUT}`); }

// Time-boxed search keeps working: the clock is driven by gas, so it ends at the same point everywhere.
const clocked = load(instrument(`module.exports = { update() { const end = performance.now() + 5; let n = 0; while (performance.now() < end) n++; return n; } };`));
console.log(`virtual-clock search iterations: ${clocked.update()} / ${clocked.update()}`);

// Worst case for metering: almost nothing happens per iteration.
const tight = `module.exports = { update() { let s = 0; for (let i = 0; i < 300000000; i++) s = (s + i * i) | 0; return s; } };`;
const tightPlain = load(tight), tightMetered = load(instrument(tight));
tightPlain.update(); tightMetered.update();
let mark = performance.now(); tightPlain.update(); const tightA = performance.now() - mark;
mark = performance.now(); tightMetered.update(); const tightB = performance.now() - mark;
console.log(`tightest loop: plain ${tightA.toFixed(0)} ms, metered ${tightB.toFixed(0)} ms, overhead ${((tightB / tightA - 1) * 100).toFixed(0)}%`);
