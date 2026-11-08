// Measures how much gas a typical bot workload burns per microsecond on this machine, the
// conversion seasons use for JavaScript budgets (`gas_per_us`). The workload mixes what bots
// do: grid searches, array work, arithmetic and many small function calls.
//
//   node runtime/js/calibrate.mjs
//
// A synthetic workload: M4 measured real bots well below it (runtime/js/bench.mjs replays
// recorded games through a bot and is the better guide; see docs/reports/m4.md). M0's
// 1500 gas per microsecond came from this script under an older, slower context kind.
import vm from 'node:vm';
import { instrument } from './instrument.mjs';

const WORKLOAD = `
function bfs(cols, rows, walls, from) {
  const dist = new Array(cols * rows).fill(255);
  const queue = [from];
  dist[from] = 0;
  for (let h = 0; h < queue.length; h++) {
    const i = queue[h], c = i % cols, r = (i - c) / cols;
    const next = [[c + 1, r], [c, r + 1], [c - 1, r], [c, r - 1]];
    for (const [nc, nr] of next) {
      if (nc < 0 || nr < 0 || nc >= cols || nr >= rows) continue;
      const j = nr * cols + nc;
      if (dist[j] === 255 && !walls[(i * 7 + j * 13) % walls.length]) { dist[j] = dist[i] + 1; queue.push(j); }
    }
  }
  return dist;
}
function march(x0, y0, x1, y1) {
  let hits = 0;
  const steps = 64;
  for (let i = 0; i <= steps; i++) {
    const t = i / steps, x = x0 + (x1 - x0) * t, y = y0 + (y1 - y0) * t;
    if (Math.floor(x) % 3 === 0 && Math.floor(y) % 5 === 0) hits++;
  }
  return hits + Math.atan2(y1 - y0, x1 - x0);
}
function work(n) {
  const walls = [];
  for (let i = 0; i < 97; i++) walls.push(i % 5 === 0);
  let acc = 0;
  for (let k = 0; k < n; k++) {
    const d = bfs(11, 7, walls, k % 77);
    acc += d[(k * 31) % 77] + march(k % 11, k % 7, (k * 3) % 11, (k * 5) % 7);
  }
  return acc;
}
`;

const source = `let __gas = 1e18; const __out = () => { throw new Error('out of gas'); };\n${instrument(WORKLOAD)}\nglobalThis.run = (n) => { const before = __gas; const v = work(n); return [before - __gas, v]; };`;
// The same kind of context the league uses (sandbox.mjs): an ordinary global.
const ctx = vm.createContext(vm.constants.DONT_CONTEXTIFY);
new vm.Script(source).runInContext(ctx);
ctx.run(200); // warm up the JIT
const rates = [];
for (let trial = 0; trial < 7; trial++) {
  const t0 = process.hrtime.bigint();
  const [gas] = ctx.run(2000);
  const us = Number(process.hrtime.bigint() - t0) / 1000;
  rates.push(gas / us);
}
rates.sort((a, b) => a - b);
const median = rates[3];
console.log(`gas per microsecond: median ${median.toFixed(1)} (range ${rates[0].toFixed(1)} to ${rates[6].toFixed(1)}), Node ${process.version}, V8 ${process.versions.v8}`);
