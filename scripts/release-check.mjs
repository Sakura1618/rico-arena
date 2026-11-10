// M7 acceptance (decision 0009): unpack an installed-package archive, start the server the
// way a user does, in a clean environment, and play one whole game through the browser
// (web/app/e2e/release.mjs).
//
//   node scripts/release-check.mjs --archive dist/rico-arena-<v>-<platform>.zip|.tar.gz
//                                  [--docker debian:12-slim] [--port 8770] [--out DIR]
//
// Clean environment:
// - Windows (and Linux without --docker): the program starts with a minimal environment
//   whose PATH holds only the system directories (C:\Windows\System32 and C:\Windows, or
//   /usr/bin and /bin), so no Rust, Node or Python of this machine is visible to it.
// - --docker IMAGE (Linux): the archive is unpacked and run inside a fresh container of a
//   bare base image (no development tools at all); the container shares the host's
//   network, so the browser on the host reaches it at 127.0.0.1.
// The browser side needs Node and Chrome, as the user's machine needs a browser.
import { execFileSync, spawn } from 'node:child_process';
import { mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const arg = (name, dflt) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : dflt;
};
const ARCHIVE = arg('--archive', null);
const DOCKER = arg('--docker', null);
const PORT = Number(arg('--port', '8770'));
const OUT = resolve(arg('--out', join(ROOT, 'web/app/e2e/out-release')));
if (!ARCHIVE) {
  console.error('usage: node scripts/release-check.mjs --archive <package archive> [--docker IMAGE] [--port 8770] [--out DIR]');
  process.exit(2);
}
const archive = resolve(ARCHIVE);
const WIN = process.platform === 'win32';
const tar = WIN ? join(process.env.SystemRoot || 'C:\\Windows', 'System32', 'tar.exe') : 'tar';

// unpack on this machine too: the manifest is what the server's answers are compared with
const where = mkdtempSync(join(tmpdir(), 'rico-release-'));
execFileSync(tar, ['-x', '-f', archive, '-C', where], { stdio: 'inherit' });
const name = readdirSync(where)[0];
const pkg = join(where, name);
const manifest = JSON.parse(readFileSync(join(pkg, 'rico-arena.json'), 'utf8'));
console.log(`package ${name}: version ${manifest.version}, commit ${manifest.commit}, kernel ${manifest.kernel}, rules ${manifest.rules}`);

let server;
const t0 = Date.now();
if (DOCKER) {
  // a fresh container: unpack inside it, then run the program as its only process
  const script = `set -e; mkdir -p /opt; tar -xzf /pkg/${basename(archive)} -C /opt; cd /opt/${name}; ls; exec ./rico-arena --no-browser --port ${PORT}`;
  server = spawn('docker', ['run', '--rm', '--name', 'rico-release', '--network', 'host', '-v', `${dirname(archive)}:/pkg:ro`, DOCKER, 'sh', '-c', script], { stdio: ['ignore', 'pipe', 'pipe'] });
} else {
  const program = join(pkg, WIN ? 'rico-arena.exe' : 'rico-arena');
  const env = WIN
    ? {
        SystemRoot: process.env.SystemRoot,
        windir: process.env.windir,
        PATH: `${process.env.SystemRoot}\\System32;${process.env.SystemRoot}`,
        TEMP: process.env.TEMP,
        TMP: process.env.TMP,
        LOCALAPPDATA: process.env.LOCALAPPDATA,
        USERPROFILE: process.env.USERPROFILE,
      }
    : { PATH: '/usr/bin:/bin', HOME: process.env.HOME, TMPDIR: process.env.TMPDIR ?? '/tmp' };
  // the user double-clicks the program: its own folder is the working directory
  server = spawn(program, ['--no-browser', '--port', String(PORT)], { cwd: pkg, env, stdio: ['ignore', 'pipe', 'pipe'] });
}
let log = '';
server.stdout.on('data', (d) => (log += d));
server.stderr.on('data', (d) => (log += d));
let exited = null;
server.on('exit', (code) => (exited = code));

// the server answers within a minute (a container image may still be pulled before)
let up = false;
while (!up && Date.now() - t0 < (DOCKER ? 180000 : 60000) && exited === null) {
  up = await fetch(`http://127.0.0.1:${PORT}/api/info`).then((r) => r.ok).catch(() => false);
  if (!up) await new Promise((r) => setTimeout(r, 200));
}
const startSeconds = (Date.now() - t0) / 1000;
console.log(up ? `server up after ${startSeconds.toFixed(1)} s` : `server did not start (exit ${exited})`);

let code = 1;
if (up) {
  try {
    execFileSync(process.execPath, [join(ROOT, 'web/app/e2e/release.mjs'), '--base', `http://127.0.0.1:${PORT}`, '--manifest', join(pkg, 'rico-arena.json'), '--out', OUT], { cwd: join(ROOT, 'web/app'), stdio: 'inherit' });
    code = 0;
  } catch {
    code = 1;
  }
}

if (DOCKER) {
  try {
    execFileSync('docker', ['stop', '-t', '5', 'rico-release'], { stdio: 'ignore' });
  } catch {}
} else {
  server.kill();
}
await new Promise((r) => (exited !== null ? r() : server.on('exit', r)));
console.log('---- server output ----');
console.log(log.trim());
console.log('-----------------------');
console.log(`start to first answer: ${startSeconds.toFixed(1)} s${DOCKER ? ' (including the container start)' : ''}`);
try {
  rmSync(where, { recursive: true, force: true });
} catch {}
process.exit(code);
