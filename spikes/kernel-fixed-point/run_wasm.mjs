// Runs the WASM build of the spike in Node and prints the same hashes as the native harness.
import { readFileSync } from 'node:fs';
import { performance } from 'node:perf_hooks';

const bytes = readFileSync(process.argv[2]);
const { instance } = await WebAssembly.instantiate(bytes, {});
const run = instance.exports.run_hash;
const hex = v => BigInt.asUintN(64, v).toString(16).padStart(16, '0');
for (const [seed, players] of [[42, 2], [42, 4], [7, 2], [7, 4]]) {
  const t0 = performance.now();
  const h = run(seed, players, 5000000);
  const ms = performance.now() - t0;
  console.log(`hash seed=${seed} players=${players} ticks=5000000 -> ${hex(h)}   (${Math.round(5000000 / ms * 1000)} ticks/s)`);
}
