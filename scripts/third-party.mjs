// Third-party licenses of what the installed package ships (decision 0009): the Rust crates
// linked into the server, the npm packages bundled into the web app, and the JavaScript
// runtime's packages. Writes every package's license files in full, and fails when a package
// can only be used under a GPL-family license (CLAUDE.md: GPL projects are not brought in).
//
//   node scripts/third-party.mjs [--out THIRD_PARTY_LICENSES.txt] [--target <rust triple>]
//
// Rust: the normal (not dev, not build) dependency closure of arena-server for the target.
// npm: the production dependency closure of web/app and runtime/js.
import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const arg = (name, dflt) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : dflt;
};
const OUT = arg('--out', null);
// the host's target by default: platform-specific crates of other systems are not shipped
const TARGET = arg('--target', null) ?? execFileSync('rustc', ['-vV'], { cwd: ROOT, encoding: 'utf8' }).match(/^host: (\S+)/m)[1];

const LICENSE_FILE = /^(licen[cs]e|copying|notice|unlicense|copyright)([-._].*)?$/i;

/** Every license-like file directly in a package directory, sorted by name. */
function licenseFiles(dir) {
  if (!dir || !existsSync(dir)) return [];
  return readdirSync(dir)
    .filter((f) => LICENSE_FILE.test(f) && statSync(join(dir, f)).isFile())
    .sort()
    .map((f) => ({ name: f, text: readFileSync(join(dir, f), 'utf8').replace(/\r\n/g, '\n').trimEnd() }));
}

/** True when every alternative of an SPDX expression is GPL-family (GPL, LGPL, AGPL). */
function gplOnly(expr) {
  if (!expr) return false;
  const alternatives = expr.replace(/[()]/g, ' ').split(/\s+OR\s+|\//i);
  return alternatives.every((a) => /\b(A|L)?GPL/i.test(a));
}

// ---- Rust ---------------------------------------------------------------------------------------
function rustPackages() {
  const args = ['metadata', '--format-version', '1', '--locked', '--filter-platform', TARGET];
  const meta = JSON.parse(execFileSync('cargo', args, { cwd: ROOT, maxBuffer: 256 << 20, encoding: 'utf8' }));
  const byId = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const members = new Set(meta.workspace_members);
  const start = meta.packages.find((p) => p.name === 'arena-server' && members.has(p.id));
  const seen = new Set();
  const stack = [start.id];
  while (stack.length) {
    const id = stack.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    for (const d of nodes.get(id)?.deps ?? []) {
      // a null kind is a normal dependency; dev and build dependencies are not shipped
      if (d.dep_kinds.some((k) => k.kind === null)) stack.push(d.pkg);
    }
  }
  return [...seen]
    .filter((id) => !members.has(id))
    .map((id) => byId.get(id))
    .map((p) => {
      const dir = dirname(p.manifest_path);
      const files = licenseFiles(dir);
      if (p.license_file && !files.some((f) => f.name === p.license_file)) {
        const f = join(dir, p.license_file);
        if (existsSync(f)) files.push({ name: p.license_file, text: readFileSync(f, 'utf8').trimEnd() });
      }
      return { kind: 'Rust crate', name: p.name, version: p.version, license: p.license ?? `see ${p.license_file}`, url: p.repository ?? '', files };
    });
}

// ---- npm ----------------------------------------------------------------------------------------
function npmPackages(projectDir) {
  const lock = JSON.parse(readFileSync(join(projectDir, 'package-lock.json'), 'utf8'));
  const out = [];
  for (const [path, info] of Object.entries(lock.packages)) {
    if (!path || info.dev || info.devOptional) continue; // the project itself, dev-only packages
    const dir = join(projectDir, path);
    const pkg = existsSync(join(dir, 'package.json')) ? JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8')) : {};
    const license = info.license ?? pkg.license ?? '';
    const name = path.replace(/^.*node_modules\//, '');
    out.push({ kind: 'npm package', name, version: info.version, license, url: pkg.homepage ?? (typeof pkg.repository === 'string' ? pkg.repository : pkg.repository?.url) ?? '', files: licenseFiles(dir) });
  }
  return out;
}

const packages = [
  ...rustPackages(),
  ...npmPackages(join(ROOT, 'web/app')),
  ...npmPackages(join(ROOT, 'runtime/js')),
].sort((a, b) => a.kind.localeCompare(b.kind) || a.name.localeCompare(b.name) || a.version.localeCompare(b.version));

// A few crates (internal parts of wasmtime and cranelift) ship no license file of their
// own; their license text is the one their project's main crate ships under the same
// declared license.
for (const p of packages.filter((x) => !x.files.length)) {
  const donor = packages.find((q) => q.files.length && q.license === p.license && q.kind === p.kind && /^(wasmtime|cranelift)$/.test(q.name))
    ?? packages.find((q) => q.files.length && q.license === p.license && q.kind === p.kind);
  if (donor) {
    p.files = donor.files;
    p.textFrom = `${donor.name} ${donor.version}`;
  }
}
const gpl = packages.filter((p) => gplOnly(p.license)).map((p) => `${p.name} ${p.version}: ${p.license}`);
const missing = packages.filter((p) => !p.files.length).map((p) => `${p.name} ${p.version}: ${p.license || 'no license field'}`);

// identical license texts are written once
const texts = new Map(); // text -> { n, files, users }
for (const p of packages) {
  p.texts = p.files.map((f) => {
    if (!texts.has(f.text)) texts.set(f.text, { n: texts.size + 1, name: f.name, users: [] });
    const t = texts.get(f.text);
    t.users.push(`${p.name} ${p.version}`);
    return t.n;
  });
}

const lines = [];
lines.push('RicoArena: third-party software in this package');
lines.push('');
lines.push(`The server program (${TARGET}) links the Rust crates below; the web app bundles the npm`);
lines.push('packages from web/app; the JavaScript bot runtime ships acorn and acorn-walk. Each package');
lines.push('is listed with the license it declares and the numbers of its license texts, which follow');
lines.push('in full, each written once. The programs also contain the Rust standard library');
lines.push('(MIT OR Apache-2.0, https://github.com/rust-lang/rust), under the same MIT and Apache-2.0 texts.');
lines.push('');
lines.push('Packages');
lines.push('--------');
for (const p of packages) {
  const from = p.textFrom ? ` (no license file of its own; the text of ${p.textFrom})` : '';
  lines.push(`${p.kind}  ${p.name} ${p.version}  ${p.license}  texts ${p.texts.map((n) => `#${n}`).join(' ')}${from}`);
  if (p.url) lines.push(`    ${p.url}`);
}
lines.push('');
for (const [text, t] of texts) {
  lines.push('='.repeat(78));
  lines.push(`Text #${t.n} (${t.name}), used by: ${[...new Set(t.users)].join(', ')}`);
  lines.push('');
  lines.push(text);
  lines.push('');
}

const counts = {};
for (const p of packages) counts[p.license] = (counts[p.license] ?? 0) + 1;
console.log(`${packages.length} third-party packages for ${TARGET}, ${texts.size} distinct license texts`);
for (const [l, n] of Object.entries(counts).sort((a, b) => b[1] - a[1])) console.log(`  ${String(n).padStart(3)}  ${l}`);
if (OUT) writeFileSync(OUT, lines.join('\n') + '\n');
for (const m of missing) console.error(`no license text: ${m}`);
for (const g of gpl) console.error(`GPL family only: ${g}`);
if (gpl.length || missing.length) process.exit(1);
