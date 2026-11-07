#!/usr/bin/env node
// Builds the debug page as one self-contained file with the kernel's WASM inlined.
//   web/debug/dist/arena-debug.html           full document: open it directly in a browser
//   web/debug/dist/arena-debug.fragment.html  body fragment for hosts that add the document shell
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(fileURLToPath(import.meta.url), '..', '..');
const r = (p) => join(root, p);

execFileSync('cargo', ['build', '--release', '-q', '-p', 'arena-wasm', '--target', 'wasm32-unknown-unknown'], {
  cwd: root,
  stdio: 'inherit',
});
const wasm = readFileSync(r('target/wasm32-unknown-unknown/release/arena_wasm.wasm'));
const page = readFileSync(r('web/debug/index.html'), 'utf8');
const app = readFileSync(r('web/debug/app.js'), 'utf8');
if (!page.includes('<!--APP-->')) throw new Error('index.html lost its <!--APP--> marker');

const script = `<script>\nconst WASM_B64 = "${wasm.toString('base64')}";\n${app}</script>\n`;
const fragment = page.replace('<!--APP-->', () => script);
const full = `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
</head>
<body>
${fragment}</body>
</html>
`;
mkdirSync(r('web/debug/dist'), { recursive: true });
writeFileSync(r('web/debug/dist/arena-debug.fragment.html'), fragment);
writeFileSync(r('web/debug/dist/arena-debug.html'), full);
console.log(`debug page: ${(full.length / 1024).toFixed(0)} KB (wasm ${(wasm.length / 1024).toFixed(0)} KB) -> web/debug/dist/`);
