#!/usr/bin/env node
// Builds the arena page with its switchable visual themes ("skins", kept at G3): one
// self-contained page with the kernel's WASM, the shared harness (web/styles/engine.js),
// every skin's template and renderer, and the shell that runs one game under the chosen skin.
//   web/styles/<skin>/skin.html   the skin's <link>s (fonts, hoisted to the page), <style> and markup
//   web/styles/<skin>/render.js   registers the skin: RicoArena.skin(name, label, factory)
// Output, one page per default skin (the viewer can switch on any of them):
//   web/styles/dist/arena-<skin>.html        body fragment, for hosts that add the document shell
//   web/styles/dist/arena-<skin>.full.html   full document: open it directly in a browser
//
//   node scripts/build-style-pages.mjs
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(fileURLToPath(import.meta.url), '..', '..');
const r = (...p) => join(root, ...p);
const SKINS = [
  { name: 'blueprint', label: '蓝图' },
  { name: 'neon', label: '霓虹' },
  { name: 'diorama', label: '沙盘' },
];

execFileSync('cargo', ['build', '--release', '-q', '-p', 'arena-wasm', '--target', 'wasm32-unknown-unknown'], {
  cwd: root,
  stdio: 'inherit',
});
const wasm = readFileSync(r('target/wasm32-unknown-unknown/release/arena_wasm.wasm')).toString('base64');
const engine = readFileSync(r('web/styles/engine.js'), 'utf8');

const links = new Set();
const templates = [];
const scripts = [];
for (const { name } of SKINS) {
  let html = readFileSync(r('web/styles', name, 'skin.html'), 'utf8');
  html = html.replace(/<link\b[^>]*>\n?/g, (tag) => { links.add(tag.trim()); return ''; });
  if (html.includes('</template>')) throw new Error(`${name}/skin.html must not contain </template>`);
  templates.push(`<template id="skin-${name}">\n${html}</template>\n`);
  scripts.push(`<script>\n${readFileSync(r('web/styles', name, 'render.js'), 'utf8')}\n</script>\n`);
}

mkdirSync(r('web/styles/dist'), { recursive: true });
for (const { name, label } of SKINS) {
  const fragment = [
    `<title>RicoArena ${label}</title>\n`,
    '<meta name="claude:viewport-fit-sides" content="cover">\n',
    ...[...links].map((l) => `${l}\n`),
    '<style>\n  html, body { height: 100%; }\n  body { margin: 0; background: #0c0b1d; }\n  [hidden] { display: none !important; }\n  .rico-skin { display: block; height: 100%; }\n</style>\n',
    ...templates,
    `<script>\nconst WASM_B64 = "${wasm}";\n${engine}\n</script>\n`,
    ...scripts,
    `<script>\nRicoArena.shell({ default: '${name}' });\n</script>\n`,
  ].join('');
  const full = `<!doctype html>\n<html lang="zh-CN">\n<head>\n<meta charset="utf-8">\n<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">\n</head>\n<body>\n${fragment}</body>\n</html>\n`;
  writeFileSync(r('web/styles/dist', `arena-${name}.html`), fragment);
  writeFileSync(r('web/styles/dist', `arena-${name}.full.html`), full);
  console.log(`arena-${name}: ${(full.length / 1024).toFixed(0)} KB -> web/styles/dist/arena-${name}.html`);
}
