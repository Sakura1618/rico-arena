#!/usr/bin/env node
// Builds the G3 style prototypes, one self-contained page per style, with the kernel's WASM,
// the shared harness (web/styles/engine.js) and the style's renderer inlined.
//   web/styles/<style>/page.html   the style's page; its <!--APP--> marker takes the scripts
//   web/styles/<style>/render.js   the style's renderer (uses the global RicoArena)
// Output, per style:
//   web/styles/dist/<style>.html        body fragment, for hosts that add the document shell
//   web/styles/dist/<style>.full.html   full document: open it directly in a browser
//
//   node scripts/build-style-pages.mjs [style ...]
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(fileURLToPath(import.meta.url), '..', '..');
const r = (...p) => join(root, ...p);

execFileSync('cargo', ['build', '--release', '-q', '-p', 'arena-wasm', '--target', 'wasm32-unknown-unknown'], {
  cwd: root,
  stdio: 'inherit',
});
const wasm = readFileSync(r('target/wasm32-unknown-unknown/release/arena_wasm.wasm')).toString('base64');
const engine = readFileSync(r('web/styles/engine.js'), 'utf8');

const wanted = process.argv.slice(2);
const styles = readdirSync(r('web/styles'), { withFileTypes: true })
  .filter((d) => d.isDirectory() && d.name !== 'dist' && existsSync(r('web/styles', d.name, 'page.html')))
  .map((d) => d.name)
  .filter((name) => wanted.length === 0 || wanted.includes(name));
if (styles.length === 0) throw new Error('no style pages found');

mkdirSync(r('web/styles/dist'), { recursive: true });
for (const name of styles) {
  const page = readFileSync(r('web/styles', name, 'page.html'), 'utf8');
  const render = readFileSync(r('web/styles', name, 'render.js'), 'utf8');
  if (!page.includes('<!--APP-->')) throw new Error(`${name}/page.html lost its <!--APP--> marker`);
  const script = `<script>\nconst WASM_B64 = "${wasm}";\n${engine}\n</script>\n<script>\n${render}\n</script>\n`;
  const fragment = page.replace('<!--APP-->', () => script);
  const full = `<!doctype html>\n<html lang="zh-CN">\n<head>\n<meta charset="utf-8">\n<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">\n</head>\n<body>\n${fragment}</body>\n</html>\n`;
  writeFileSync(r('web/styles/dist', `${name}.html`), fragment);
  writeFileSync(r('web/styles/dist', `${name}.full.html`), full);
  console.log(`${name}: ${(full.length / 1024).toFixed(0)} KB -> web/styles/dist/${name}.html`);
}
