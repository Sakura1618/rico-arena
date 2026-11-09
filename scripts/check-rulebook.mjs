#!/usr/bin/env node
// M1 acceptance check for the rulebook and the black-box calibration data.
//  1. every rule in the rulebook carries a source tag (实测, 推断 or 自定);
//  2. every parameter is referenced by a rule, measured parameters stay within 2% of the
//     calibration mean, and kernel integers match the declared value and unit;
//  3. every base quantity in the calibration data has at least 3 trials within 2% of their mean;
//  4. rule ids cited in other documents exist;
//  5. no file outside CLAUDE.md uses the original game's name;
//  6. the kernel's parameter module matches the table, and KERNEL_VERSION matches the rulebook.
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(fileURLToPath(import.meta.url), '..', '..');
const read = (p) => readFileSync(join(root, p), 'utf8');
const errors = [];
const fail = (msg) => errors.push(msg);
const TOLERANCE = 0.02;
const SOURCES = new Set(['实测', '推断', '自定']);

// ---- 1. rules ------------------------------------------------------------------------
const RULEBOOK = 'docs/rulebook/rulebook-v2.md';
const ruleText = read(RULEBOOK);
const rules = new Map();
const blocks = ruleText.split(/^(?=### )/m).filter((b) => b.startsWith('### '));
for (const block of blocks) {
  const lines = block.split('\n');
  const head = lines[0].match(/^### (R-[A-Z]+-\d{3}) (\S.*)$/);
  if (!head) { fail(`${RULEBOOK}: heading without a rule id: "${lines[0]}"`); continue; }
  const [, id, title] = head;
  if (rules.has(id)) fail(`${RULEBOOK}: duplicate rule id ${id}`);
  const sourceLine = lines[1] ?? '';
  const m = sourceLine.match(/^来源：(\S{2})(?:（(.+)）)?$/);
  if (!m) { fail(`${id}: second line must be "来源：<tag>", got "${sourceLine}"`); continue; }
  const [, primary, extra] = m;
  if (!SOURCES.has(primary)) fail(`${id}: unknown source tag "${primary}"`);
  for (const t of extra ? [...extra.matchAll(/[：:]\s*(\S{2})/g)].map((x) => x[1]) : []) {
    if (!SOURCES.has(t)) fail(`${id}: unknown secondary source tag "${t}"`);
  }
  const paramLine = lines.find((l) => l.startsWith('参数：'));
  const params = paramLine ? paramLine.slice(3).split(/[,，]\s*/).map((s) => s.trim()).filter(Boolean) : [];
  const body = lines.slice(2).filter((l) => l.trim() && !l.startsWith('参数：'));
  if (!body.length) fail(`${id}: rule has no text`);
  rules.set(id, { title, primary, params });
}
if (rules.size === 0) fail(`${RULEBOOK}: no rules found`);

// ---- 2. calibration data ---------------------------------------------------------------
const DATA = ['calibration/data/m1-blackbox.json', 'calibration/data/m6-weapons.json'];
const stats = new Map();
const quantities = [];
for (const f of DATA) for (const [key, q] of Object.entries(JSON.parse(read(f)).quantities)) {
  if (quantities.some(([k]) => k === key)) fail(`${f}: quantity ${key} is defined twice`);
  quantities.push([key, q]);
}
for (const [key, q] of quantities) {
  const values = (q.trials ?? []).map((t) => (typeof t === 'number' ? t : t.value)).filter((v) => typeof v === 'number');
  if (!values.length) continue;
  const mean = values.reduce((a, b) => a + b, 0) / values.length;
  const dev = mean === 0 ? 0 : Math.max(...values.map((v) => Math.abs(v - mean) / Math.abs(mean)));
  stats.set(key, { n: values.length, mean, dev, base: q.base === true, unit: q.unit });
  if (q.base === true) {
    if (values.length < 3) fail(`calibration data: base quantity ${key} has ${values.length} trials, needs at least 3`);
    if (dev > TOLERANCE) fail(`calibration data: base quantity ${key} deviates ${(dev * 100).toFixed(2)}% from its mean`);
  }
}

// ---- 3. parameters --------------------------------------------------------------------
const PARAMS = 'docs/rulebook/params-v2.json';
const pdoc = JSON.parse(read(PARAMS));
const U = pdoc.units;
const toKernel = {
  u: (v) => v * U.cell_units,
  'u/tick': (v) => (v * U.cell_units) / U.tick_hz,
  'au/tick': (v) => (v * U.angle_units) / (2 * Math.PI) / U.tick_hz,
  au: (v) => (v * U.angle_units) / 360,
  tick: (v) => v * U.tick_hz,
  count: (v) => v,
  '1/1024': (v) => v * 1024,
};
const referenced = new Set([...rules.values()].flatMap((r) => r.params));
const paramIds = new Set();
for (const p of pdoc.params) {
  if (paramIds.has(p.id)) fail(`${PARAMS}: duplicate parameter ${p.id}`);
  paramIds.add(p.id);
  if (!SOURCES.has(p.source)) fail(`${p.id}: unknown source "${p.source}"`);
  if (!referenced.has(p.id)) fail(`${p.id}: not referenced by any rule`);
  if (p.source === '实测') {
    const s = stats.get(p.calibration);
    if (!s) { fail(`${p.id}: calibration key "${p.calibration}" has no trials in the calibration data`); }
    else if (typeof p.value === 'number') {
      const off = s.mean === 0 ? Math.abs(p.value) : Math.abs(p.value - s.mean) / Math.abs(s.mean);
      if (off > TOLERANCE) fail(`${p.id}: value ${p.value} is ${(off * 100).toFixed(2)}% away from the measured mean ${s.mean.toFixed(5)}`);
      p.off = off;
    }
  }
  if (p.kernel) {
    const conv = toKernel[p.kernel.unit];
    if (!conv) fail(`${p.id}: unknown kernel unit "${p.kernel.unit}"`);
    else {
      const ks = [p.kernel.value].flat(), vs = [p.value].flat();
      if (ks.length !== vs.length || !ks.every(Number.isInteger)) fail(`${p.id}: kernel value must be an integer, or a range like the value`);
      else ks.forEach((kv, i) => {
        const want = conv(vs[i]);
        const limit = p.kernel.unit === 'count' ? 0 : 0.5 + 1e-9;
        if (Math.abs(kv - want) > limit) fail(`${p.id}: kernel ${kv} ${p.kernel.unit} does not round ${vs[i]} (expected ${want.toFixed(3)})`);
      });
    }
  }
}
for (const id of referenced) if (!paramIds.has(id)) fail(`${RULEBOOK}: rule cites unknown parameter ${id}`);

// ---- 4. rule ids cited elsewhere ----------------------------------------------------------
const CITING = ['docs/rulebook/diff-vs-reference.md', 'docs/rulebook/README.md', 'calibration/README.md'];
for (const f of CITING) {
  let text; try { text = read(f); } catch { continue; }
  for (const m of text.matchAll(/R-[A-Z]+-\d{3}/g)) if (!rules.has(m[0])) fail(`${f}: cites unknown rule ${m[0]}`);
}
for (const m of ruleText.matchAll(/R-[A-Z]+-\d{3}/g)) if (!rules.has(m[0])) fail(`${RULEBOOK}: cites unknown rule ${m[0]}`);

// ---- 5. original name ---------------------------------------------------------------------
const NAME = new RegExp(['tank', 'trouble'].join('[\\s_.-]*'), 'i');
const SKIP_DIRS = new Set(['.git', 'target', 'node_modules', 'target-check']);
const TEXT = /\.(md|json|js|mjs|ts|rs|toml|ya?ml|sh|py|txt|c|html|css)$/i;
const walk = (dir) => {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    const st = statSync(p);
    const rel = relative(root, p).replaceAll('\\', '/');
    // data/ is the local server's working directory (gitignored); it holds absolute paths.
    if (st.isDirectory()) { if (!SKIP_DIRS.has(name) && rel !== 'data') walk(p); continue; }
    if (rel === 'CLAUDE.md' || !TEXT.test(name) || st.size > 2_000_000) continue;
    const lines = readFileSync(p, 'utf8').split('\n');
    lines.forEach((l, i) => { if (NAME.test(l)) fail(`${rel}:${i + 1}: uses the original game's name`); });
  }
};
walk(root);

// ---- 6. kernel parameters and version --------------------------------------------------------
const PARAMS_RS = 'crates/arena-core/src/params.rs';
const byId = new Map(pdoc.params.map((p) => [p.id, p]));
const tagged = new Set();
for (const line of read(PARAMS_RS).split(/\r?\n/)) {
  const m = line.match(/^pub const (\w+): [^=]+= (.+); \/\/ ([\w.]+)$/);
  if (!m) continue;
  const [, name, raw, id] = m;
  tagged.add(id);
  const value = JSON.parse(raw.replaceAll('_', ''));
  let want;
  if (id.startsWith('units.')) want = U[id.slice(6)];
  else if (byId.has(id)) { const p = byId.get(id); want = p.kernel ? p.kernel.value : p.value; }
  else { fail(`${PARAMS_RS}: ${name} is tagged with unknown parameter ${id}`); continue; }
  if (JSON.stringify(value) !== JSON.stringify(want)) fail(`${PARAMS_RS}: ${name} = ${raw} but ${id} is ${JSON.stringify(want)}`);
}
for (const p of pdoc.params) if (!tagged.has(p.id)) fail(`${p.id}: no constant in ${PARAMS_RS} carries this parameter`);
// R-TICK-004: RULE_PARAMS lists every tagged constant in declaration order (ranges by both
// ends), then the three derived geometry values.
{
  const src = read(PARAMS_RS);
  const order = [];
  for (const line of src.split(/\r?\n/)) {
    const m = line.match(/^pub const (\w+): ([^=]+)= .+; \/\/ [\w.]+$/);
    if (m) order.push(...(m[2].trim().startsWith('[') ? [`${m[1]}[0]`, `${m[1]}[1]`] : [m[1]]));
  }
  order.push('WALL_HALF', 'BARREL_CENTER', 'BARREL_HALF_LENGTH');
  const body = src.match(/pub const RULE_PARAMS: \[i64; (\d+)\] = \[([\s\S]*?)\];/);
  if (!body) fail(`${PARAMS_RS}: RULE_PARAMS not found`);
  else {
    const listed = [...body[2].matchAll(/^\s*([\w[\]]+) as i64,/gm)].map((m) => m[1]);
    if (JSON.stringify(listed) !== JSON.stringify(order)) fail(`${PARAMS_RS}: RULE_PARAMS does not list the tagged constants in declaration order plus the derived geometry`);
    if (Number(body[1]) !== order.length) fail(`${PARAMS_RS}: RULE_PARAMS has length ${body[1]}, expected ${order.length}`);
  }
}
const kv = read('crates/arena-core/src/lib.rs').match(/pub const KERNEL_VERSION: u32 = (\d+);/);
const rv = ruleText.slice(0, 400).match(/KERNEL_VERSION` (\d+)/);
if (!kv || !rv) fail('cannot find KERNEL_VERSION in the kernel or in the rulebook header');
else if (kv[1] !== rv[1]) fail(`KERNEL_VERSION is ${kv[1]} in the kernel but ${rv[1]} in the rulebook header`);

// ---- report -----------------------------------------------------------------------------
const bySource = {};
for (const r of rules.values()) bySource[r.primary] = (bySource[r.primary] ?? 0) + 1;
console.log(`rules: ${rules.size} (${Object.entries(bySource).map(([k, v]) => `${k} ${v}`).join(', ')})`);
console.log(`parameters: ${pdoc.params.length}, referenced by rules: ${[...paramIds].filter((id) => referenced.has(id)).length}, kernel constants checked: ${tagged.size}`);
if (kv) console.log(`kernel version: ${kv[1]}`);
console.log('base quantities (trials, mean, max deviation from mean):');
for (const [k, s] of stats) if (s.base) console.log(`  ${k.padEnd(26)} n=${String(s.n).padStart(2)}  mean=${s.mean.toPrecision(6).padEnd(9)} ${s.unit.padEnd(7)} dev=${(s.dev * 100).toFixed(2)}%`);
console.log('measured parameters (rule value vs measured mean):');
for (const p of pdoc.params) if (p.off !== undefined) console.log(`  ${p.id.padEnd(26)} ${String(p.value).padEnd(6)} ${p.unit.padEnd(7)} off=${(p.off * 100).toFixed(2)}%`);
if (errors.length) {
  console.error(`\n${errors.length} problem(s):`);
  for (const e of errors) console.error(`  - ${e}`);
  process.exit(1);
}
console.log('\nrulebook check passed');
