// Builds the kernel's browser binding (crates/arena-wasm) and copies it, with the bundled
// policy (models/duel-m6.policy), into web/app/src/generated/ for the web app's build.
//   node scripts/build-app-wasm.mjs
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
execFileSync('cargo', ['build', '--release', '-q', '-p', 'arena-wasm', '--target', 'wasm32-unknown-unknown'], { cwd: root, stdio: 'inherit' });
const out = join(root, 'web/app/src/generated');
mkdirSync(out, { recursive: true });
copyFileSync(join(root, 'target/wasm32-unknown-unknown/release/arena_wasm.wasm'), join(out, 'arena.wasm'));
copyFileSync(join(root, 'models/duel-m6.policy'), join(out, 'duel-m6.policy'));
console.log('web/app/src/generated: arena.wasm, duel-m6.policy');
