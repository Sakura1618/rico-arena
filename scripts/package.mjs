// Builds the installable package for this machine's platform (decision 0009): a folder with
// the server program, the web app, the bundled bots and models, the bot runtimes' files,
// documentation and third-party licenses, archived as dist/rico-arena-<version>-<platform>
// .zip (Windows) or .tar.gz (Linux, macOS).
//
//   node scripts/package.mjs [--out dist] [--skip-npm-ci] [--require-all]
//
// --skip-npm-ci  reuse the installed node_modules of web/app and runtime/js
// --require-all  fail instead of leaving out the C++ baseline bot when clang is missing
//                (CI builds every bot)
import { execFileSync, execSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const arg = (name, dflt) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : dflt;
};
const OUT = resolve(ROOT, arg('--out', 'dist'));
const SKIP_NPM_CI = process.argv.includes('--skip-npm-ci');
const REQUIRE_ALL = process.argv.includes('--require-all');
const WIN = process.platform === 'win32';

const step = (s) => console.log(`\n== ${s}`);
const sh = (cmd, env = {}) => execSync(cmd, { cwd: ROOT, stdio: 'inherit', env: { ...process.env, ...env } });
const out = (cmd, args) => execFileSync(cmd, args, { cwd: ROOT, encoding: 'utf8' }).trim();
const has = (cmd, args = ['--version']) => {
  try {
    execFileSync(cmd, args, { stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
};

const version = readFileSync(join(ROOT, 'Cargo.toml'), 'utf8').match(/\[workspace\.package\][^[]*?\nversion = "([^"]+)"/)[1];
const rustTarget = out('rustc', ['-vV']).match(/^host: (\S+)/m)[1];
const platform = `${{ win32: 'windows', linux: 'linux', darwin: 'macos' }[process.platform] ?? process.platform}-${process.arch}`;
const dirty = out('git', ['status', '--porcelain']).length > 0;
const commit = out('git', ['rev-parse', '--short=12', 'HEAD']) + (dirty ? '-dirty' : '');
const name = `rico-arena-${version}-${platform}`;
const PKG = join(OUT, name);
console.log(`packaging ${name} (${rustTarget}, commit ${commit})`);

// ---- build ----------------------------------------------------------------------------------
step('web app');
if (!SKIP_NPM_CI) sh('npm ci --prefix web/app');
sh('npm run build --prefix web/app');

step('JavaScript bot runtime');
if (!SKIP_NPM_CI) sh('npm ci --prefix runtime/js');

step('server program');
// a separate target directory: the static C runtime flag would otherwise rebuild every
// crate of the everyday debug and release builds
const TARGET_DIR = join(ROOT, 'target', 'package');
sh('cargo build --release --locked -p arena-server', {
  CARGO_TARGET_DIR: TARGET_DIR,
  // a clean Windows may lack the Visual C++ runtime: link it statically
  ...(WIN ? { RUSTFLAGS: '-C target-feature=+crt-static' } : {}),
});
const exe = join(TARGET_DIR, 'release', WIN ? 'arena-server.exe' : 'arena-server');
const info = JSON.parse(out(exe, ['--version']));
if (info.version !== version) throw new Error(`the program says version ${info.version}, Cargo.toml ${version}`);

step('baseline bots (WebAssembly)');
sh('cargo build --release --locked --target wasm32-unknown-unknown --manifest-path sdk/rust/Cargo.toml');
const rustBot = join(ROOT, 'sdk/rust/target/wasm32-unknown-unknown/release/basic_bot.wasm');
let cppBot = join(ROOT, 'sdk/cpp/build/basic.wasm');
const skipped = [];
if (has(process.env.CXX || 'clang++')) {
  sh('sh sdk/cpp/build.sh sdk/cpp/bots/basic.cpp sdk/cpp/build/basic.wasm');
} else if (REQUIRE_ALL) {
  throw new Error('clang++ is missing: the C++ baseline bot cannot be built (--require-all)');
} else if (existsSync(cppBot)) {
  console.log(`clang++ is missing: using the existing ${cppBot}`);
} else {
  console.log('clang++ is missing: the package goes without the C++ baseline bot');
  skipped.push('cpp-basic');
  cppBot = null;
}

// ---- assemble -------------------------------------------------------------------------------
step(`assemble ${PKG}`);
rmSync(PKG, { recursive: true, force: true });
mkdirSync(PKG, { recursive: true });
const copy = (from, to = from, filter) => cpSync(join(ROOT, from), join(PKG, to), { recursive: true, filter });
const noCache = (src) => !/__pycache__|\.pyc$/.test(src);

const programName = WIN ? 'rico-arena.exe' : 'rico-arena';
cpSync(exe, join(PKG, programName));
if (!WIN) chmodSync(join(PKG, programName), 0o755);
copy('web/app/dist', 'app');
for (const m of ['duel-m6.policy', 'duel-m3.policy']) copy(`models/${m}`);
mkdirSync(join(PKG, 'bots'));
cpSync(rustBot, join(PKG, 'bots/rust-basic.wasm'));
if (cppBot) cpSync(cppBot, join(PKG, 'bots/cpp-basic.wasm'));
// the TypeScript and Python baseline bots with what their runtimes load
copy('sdk/ts/src');
copy('sdk/ts/bots/basic.ts');
copy('sdk/python/rico_bot', 'sdk/python/rico_bot', noCache);
copy('sdk/python/bots/basic.py');
for (const f of ['worker.mjs', 'sandbox.mjs', 'instrument.mjs', 'package.json']) copy(`runtime/js/${f}`);
for (const m of ['acorn', 'acorn-walk']) copy(`runtime/js/node_modules/${m}`);
for (const f of ['bots.md', 'observation-v2.md']) copy(`docs/ai/${f}`);
copy('docs/rulebook/rulebook-v2.md');

const manifest = {
  name: 'RicoArena',
  version,
  commit,
  target: platform,
  rustTarget,
  kernel: info.kernel,
  rules: info.rules,
  api: info.api,
  bots: ['builtin', 'duel-m6', 'duel-m3', 'rust-basic', ...(cppBot ? ['cpp-basic'] : []), 'ts-basic', 'py-basic'],
};
writeFileSync(join(PKG, 'rico-arena.json'), JSON.stringify(manifest, null, 2) + '\n');
let readme = readFileSync(join(ROOT, 'scripts/package-readme.txt'), 'utf8');
for (const [k, v] of Object.entries({ version, target: platform, commit, kernel: info.kernel, rules: info.rules, api: info.api })) {
  readme = readme.replaceAll(`{{${k}}}`, String(v));
}
if (WIN) readme = readme.replace(/\r?\n/g, '\r\n'); // Notepad on older Windows
writeFileSync(join(PKG, 'README.txt'), readme);

step('third-party licenses');
execFileSync(process.execPath, [join(ROOT, 'scripts/third-party.mjs'), '--out', join(PKG, 'THIRD_PARTY_LICENSES.txt'), '--target', rustTarget], { cwd: ROOT, stdio: 'inherit' });

// ---- archive --------------------------------------------------------------------------------
step('archive');
const archive = join(OUT, `${name}.${WIN ? 'zip' : 'tar.gz'}`);
rmSync(archive, { force: true });
if (WIN) {
  // Windows' own bsdtar writes zip archives (-a picks the format from the name)
  execFileSync(join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'tar.exe'), ['-a', '-c', '-f', archive, '-C', OUT, name], { stdio: 'inherit' });
} else {
  execFileSync('tar', ['-czf', archive, '-C', OUT, name], { stdio: 'inherit' });
}
const bytes = readFileSync(archive);
const sha = createHash('sha256').update(bytes).digest('hex');
writeFileSync(`${archive}.sha256`, `${sha}  ${name}.${WIN ? 'zip' : 'tar.gz'}\n`);

const size = (p) => (statSync(p).isDirectory() ? readdirSync(p).reduce((s, f) => s + size(join(p, f)), 0) : statSync(p).size);
console.log(`\n${archive}`);
console.log(`  ${(bytes.length / 1048576).toFixed(1)} MB archived, ${(size(PKG) / 1048576).toFixed(1)} MB unpacked`);
console.log(`  sha256 ${sha}`);
console.log(`  version ${version}, commit ${commit}, kernel ${info.kernel}, rules ${info.rules}, protocol ${info.api}`);
if (skipped.length) console.log(`  left out: ${skipped.join(', ')}`);
if (dirty) console.log('  note: built from a working tree with uncommitted changes');
