#!/usr/bin/env node
// Prints the golden scenario hashes computed by the WASM build of the kernel, in the same
// format as `arena-check hashes`: "<index> <16 hex digits>", then the built-in bot games
// as "bot-<index> <16 hex digits>".
import { readFileSync } from 'node:fs';

const path = process.argv[2];
if (!path) {
  console.error('usage: node scripts/wasm-hashes.mjs <arena_wasm.wasm>');
  process.exit(2);
}
const { instance } = await WebAssembly.instantiate(readFileSync(path), {});
const e = instance.exports;
const n = e.arena_golden_count();
for (let i = 0; i < n; i++) {
  const h = BigInt.asUintN(64, e.arena_golden(i));
  console.log(`${i} ${h.toString(16).padStart(16, '0')}`);
}
const nb = e.arena_bot_golden_count();
for (let i = 0; i < nb; i++) {
  const h = BigInt.asUintN(64, e.arena_bot_golden(i));
  console.log(`bot-${i} ${h.toString(16).padStart(16, '0')}`);
}
