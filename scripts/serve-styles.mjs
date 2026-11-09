#!/usr/bin/env node
// Serves the built style prototypes (web/styles/dist) on http://localhost:8766; the root
// lists them. Build first: node scripts/build-style-pages.mjs
import { createServer } from 'node:http';
import { readdir, readFile } from 'node:fs/promises';
import { join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';

const dir = join(fileURLToPath(import.meta.url), '..', '..', 'web', 'styles', 'dist');
const port = Number(process.env.PORT ?? 8766);
createServer(async (req, res) => {
  const path = decodeURIComponent(new URL(req.url, 'http://x').pathname);
  if (path === '/') {
    const pages = (await readdir(dir).catch(() => [])).filter((f) => f.endsWith('.full.html'));
    const links = pages.map((f) => `<li><a href="/${f}">${f.replace('.full.html', '')}</a></li>`).join('');
    res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    res.end(`<!doctype html><meta charset="utf-8"><title>RicoArena styles</title><ul>${links}</ul>`);
    return;
  }
  const file = normalize(join(dir, path));
  if (!file.startsWith(dir)) { res.writeHead(403).end(); return; }
  try {
    const body = await readFile(file);
    res.writeHead(200, { 'content-type': file.endsWith('.html') ? 'text/html; charset=utf-8' : 'application/octet-stream' });
    res.end(body);
  } catch {
    res.writeHead(404).end('not found');
  }
}).listen(port, () => console.log(`style pages on http://localhost:${port}`));
