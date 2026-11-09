#!/usr/bin/env node
// Checks that two runs of the same season configuration came out the same (M6 acceptance:
// "赛季全程可复现"). Every game's record must match line for line, the replays byte for byte
// and the ratings value for value. Wall-clock timings are reporting only and are left out
// of the comparison: they are the only thing allowed to differ.
//
//   node scripts/compare-seasons.mjs runs/s1-a runs/s1-b
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const [a, b] = process.argv.slice(2);
if (!a || !b) {
  console.error('usage: node scripts/compare-seasons.mjs <season dir> <season dir>');
  process.exit(2);
}
const problems = [];
const read = (dir, f) => readFileSync(join(dir, f));

// Wall-clock fields, at any depth of a JSON value; everything else is compared as parsed.
const WALL = new Set(['wall_us_total', 'wall_us_max', 'wall_us_mean', 'seconds']);
const drop = (v) =>
  Array.isArray(v) ? v.map(drop)
  : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).filter(([k]) => !WALL.has(k)).map(([k, x]) => [k, drop(x)]))
  : v;
const strip = (text) => JSON.stringify(drop(JSON.parse(text)));

const ga = read(a, 'games.jsonl').toString().trim().split('\n');
const gb = read(b, 'games.jsonl').toString().trim().split('\n');
if (ga.length !== gb.length) problems.push(`games.jsonl: ${ga.length} vs ${gb.length} games`);
let differ = 0;
for (let i = 0; i < Math.min(ga.length, gb.length); i++) {
  if (strip(ga[i]) !== strip(gb[i])) {
    if (differ < 5) problems.push(`games.jsonl line ${i + 1} differs:\n  ${strip(ga[i]).slice(0, 300)}\n  ${strip(gb[i]).slice(0, 300)}`);
    differ += 1;
  }
}
if (differ) problems.push(`${differ} game records differ`);

const ra = read(a, 'replays.bin'), rb = read(b, 'replays.bin');
if (!ra.equals(rb)) problems.push(`replays.bin differs (${ra.length} vs ${rb.length} bytes)`);

if (strip(read(a, 'ratings.json').toString()) !== strip(read(b, 'ratings.json').toString())) problems.push('ratings.json differs');

if (problems.length) {
  console.error(problems.join('\n'));
  process.exit(1);
}
console.log(`same season: ${ga.length} games, ${ra.length} bytes of replays, ratings identical (wall-clock timings excluded)`);
