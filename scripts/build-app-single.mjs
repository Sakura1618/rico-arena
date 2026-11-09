// Builds the web app as one self-contained page for sharing without the local server:
// play and replays work, league and training say they need the server. Output:
//   web/app/dist-single/index.html       a full document (open it directly)
//   web/app/dist-single/rico-arena.html  the same without the document skeleton (for hosts
//                                        that wrap pages in their own, such as artifacts)
//   node scripts/build-app-single.mjs
import { execSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const app = join(dirname(fileURLToPath(import.meta.url)), '..', 'web', 'app');
execSync('npm run wasm', { cwd: app, stdio: 'inherit' });
execSync('npx tsc --noEmit', { cwd: app, stdio: 'inherit' });
execSync('npx vite build --mode single', { cwd: app, stdio: 'inherit' });
const html = readFileSync(join(app, 'dist-single', 'index.html'), 'utf8');
const head = html.slice(html.indexOf('<head>') + 6, html.indexOf('</head>'));
const body = html.slice(html.indexOf('<body>') + 6, html.lastIndexOf('</body>'));
const pick = (re) => [...head.matchAll(re)].map((m) => m[0]);
const title = pick(/<title>[\s\S]*?<\/title>/g);
const icon = pick(/<link rel="icon"[^>]*>/g);
const styles = pick(/<style[\s\S]*?<\/style>/g);
const scripts = pick(/<script[\s\S]*?<\/script>/g);
const fragment = [...title, ...icon, ...styles, body.trim(), ...scripts].join('\n');
writeFileSync(join(app, 'dist-single', 'rico-arena.html'), fragment);
console.log(`dist-single/rico-arena.html: ${(fragment.length / 1048576).toFixed(2)} MB`);
