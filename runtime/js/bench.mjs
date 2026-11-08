// Measures a JavaScript bot on real games: how much slower the gas meter makes it, and how
// much gas it burns per microsecond on this machine (the `gas_per_us` a season should use).
//
// 1. Record games: run a season with RICO_RECORD set to an empty directory, e.g.
//      RICO_RECORD=runs/js-record ./target/release/arena-league run seasons/smoke.json
//    Every worker appends the START and STATE frames it receives to <dir>/<pid>.bin.
// 2. Replay them through the bot, metered and unmetered, in alternating trials:
//      node runtime/js/bench.mjs runs/js-record sdk/ts/bots/basic.ts
//    Each game runs in a fresh context, so every trial includes JIT warm-up and varies by
//    several percent; the default 11 trials give a stable median.
//
// Only decisions are timed (start messages are not), each game in a fresh context, as in
// the league. Every recorded slot is replayed through the given bot, so record a season
// whose only JavaScript entrant is that bot.
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { load, plain } from './sandbox.mjs';
import { readStart, readState } from '../../sdk/ts/src/protocol.ts';

const [dir, bot, trialsArg] = process.argv.slice(2);
if (!dir || !bot) {
  console.error('usage: node runtime/js/bench.mjs <record dir> <bot file> [trials]');
  process.exit(2);
}
const TRIALS = Number(trialsArg || 11);
const START = 1, STATE = 2;

// games: [{ start, states: [] }] from every file and slot.
const games = [];
for (const name of readdirSync(dir).filter((f) => f.endsWith('.bin')).sort()) {
  const b = readFileSync(join(dir, name));
  const open = new Map();
  for (let at = 0; at + 12 <= b.length;) {
    const len = b.readUInt32LE(at), kind = b.readUInt32LE(at + 4), slot = b.readUInt32LE(at + 8);
    const payload = b.subarray(at + 12, at + 12 + len);
    at += 12 + len;
    const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
    if (kind === START) {
      const g = { start: readStart(view), states: [] };
      games.push(g);
      open.set(slot, g);
    } else if (kind === STATE && open.has(slot)) {
      const st = readState(view);
      st.tanks = st.tanks.slice(0, st.players);
      st.bullets = st.bullets.slice(0, st.bulletCount);
      open.get(slot).states.push(plain(st));
    }
  }
}
const decisions = games.reduce((n, g) => n + g.states.length, 0);
if (!decisions) {
  console.error(`no recorded decisions in ${dir}`);
  process.exit(1);
}

const GAS = 1e15;
const opts = { gasStart: GAS, gasDecide: GAS, gasPerMs: 1e6 };

/** Plays every recorded game; returns [decide microseconds, gas used]. */
function pass(metered) {
  let ns = 0n, gas = 0;
  for (const g of games) {
    const entry = load(bot, opts, g.start, { metered });
    entry('start', plain(g.start), GAS);
    for (const st of g.states) {
      const t0 = process.hrtime.bigint();
      const r = entry('decide', st, GAS);
      ns += process.hrtime.bigint() - t0;
      if (r[0] !== 0) throw new Error(`decision failed with status ${r[0]}`);
      gas += r[1];
    }
  }
  return [Number(ns) / 1000, gas];
}

pass(true); pass(false); // warm up both versions
const metered = [], plainRuns = [];
let gas = 0;
for (let t = 0; t < TRIALS; t++) {
  const order = t % 2 ? [false, true] : [true, false];
  for (const m of order) {
    const [us, g] = pass(m);
    (m ? metered : plainRuns).push(us);
    if (m) gas = g;
  }
}
const median = (xs) => [...xs].sort((a, b) => a - b)[xs.length >> 1];
const m = median(metered), u = median(plainRuns);
console.log(JSON.stringify({
  bot,
  games: games.length,
  decisions,
  metered_us_per_decision: +(m / decisions).toFixed(2),
  unmetered_us_per_decision: +(u / decisions).toFixed(2),
  overhead: +((m / u - 1)).toFixed(3),
  gas_per_decision: Math.round(gas / decisions),
  gas_per_us: +(gas / m).toFixed(1),
  trials: TRIALS,
  node: process.version,
  v8: process.versions.v8,
}));
