// Baseline throughput of the reference engine. Usage: node bench.mjs <repoRoot> [secondsPerCase]
// Scripted pseudo-random policy, no bot code. Separates three costs:
//   step    : ArenaWorld.step only (physics + rules)
//   observe : step + observe() per living tank (what a bot is handed each tick)
//   clone   : step + observe() + structuredClone (approximates the Worker postMessage boundary)
import { pathToFileURL } from 'node:url';
import { performance } from 'node:perf_hooks';
import { join } from 'node:path';

const root = process.argv[2];
const seconds = Number(process.argv[3] || 6);
const imp = p => import(pathToFileURL(join(root, p)).href);
const { ArenaWorld } = await imp('engine/arena/world.js');
const { observe } = await imp('engine/arena/observation.js');
const { createRng } = await imp('engine/rng.js');

function makePolicy(rng, fireProb) {
  let move = 1, turn = 0, left = 0;
  return () => {
    if (left-- <= 0) { left = 10 + Math.floor(rng() * 30); move = [1, 1, 0.6, -1, 0][Math.floor(rng() * 5)]; turn = rng() * 2 - 1; }
    return { move, turn, fire: rng() < fireProb, special: rng() < 0.02 };
  };
}

function run({ players, mode, fireProb, powerups }) {
  const entrants = Array.from({ length: players }, (_, i) => ({ id: `p${i}`, name: `p${i}`, color: '#888888' }));
  let ticks = 0, games = 0, seed = 1000, sink = 0, bulletSamples = 0, bulletSum = 0;
  const deadline = performance.now() + seconds * 1000;
  const start = performance.now();
  while (performance.now() < deadline) {
    const world = new ArenaWorld(entrants, { seed: seed++, timeout: 60, powerups, wallBreak: false });
    const rng = createRng(seed * 7919);
    const pol = Object.fromEntries(entrants.map(e => [e.id, makePolicy(rng, fireProb)]));
    while (!world.result) {
      const actions = {};
      for (const e of entrants) {
        const alive = world.actors.find(a => a.id === e.id).tank.alive;
        if (mode !== 'step' && alive) {
          const obs = observe(world, e.id);
          sink += mode === 'clone' ? structuredClone(obs).tick : obs.tick;
        }
        actions[e.id] = pol[e.id]();
      }
      world.step(actions);
      ticks++;
      if ((ticks & 63) === 0) { bulletSamples++; bulletSum += world.bullets.length; }
    }
    games++;
  }
  const elapsed = (performance.now() - start) / 1000;
  return { players, mode, fireProb, powerups, tps: Math.round(ticks / elapsed), usPerTick: +(1e6 * elapsed / ticks).toFixed(2),
    xRealtime: Math.round(ticks / elapsed / 60), games, avgTicks: Math.round(ticks / games), avgBullets: +(bulletSum / Math.max(1, bulletSamples)).toFixed(2), sink: sink & 1 };
}

// Warm-up so the JIT has settled before anything is timed.
const saved = seconds;
for (const c of [{ players: 2, mode: 'clone', fireProb: 0.05, powerups: true }]) run(c);
void saved;

const cases = [
  { players: 2, mode: 'step', fireProb: 0, powerups: false },
  { players: 2, mode: 'step', fireProb: 0.05, powerups: true },
  { players: 2, mode: 'observe', fireProb: 0.05, powerups: true },
  { players: 2, mode: 'clone', fireProb: 0.05, powerups: true },
  { players: 4, mode: 'step', fireProb: 0.05, powerups: true },
  { players: 4, mode: 'observe', fireProb: 0.05, powerups: true },
  { players: 4, mode: 'clone', fireProb: 0.05, powerups: true },
];
for (const c of cases) console.log(JSON.stringify(run(c)));
