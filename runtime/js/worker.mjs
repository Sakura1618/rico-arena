// JavaScript / TypeScript bot worker. One process serves one seat of one league thread; each bot in a
// game gets a slot with its own fresh V8 context, so no state survives between games.
//
// Host -> worker frames: u32 payload length | u32 kind | u32 slot | payload.
//   OPEN  (20): JSON {path, source?, gasStart, gasDecide, gasPerMs} -> RESULT
//               (the league sends the source: under Node's permission model this
//               process may read only its own files and the TypeScript SDK)
//   START  (1): Start message bytes                         -> RESULT
//   STATE  (2): State message bytes                         -> RESULT (with the action)
//   CLOSE (23): no payload                                  -> no reply
//   PROBE (24): no payload  -> RESULT whose log is JSON {permission, readTemp, childProcess}
// Worker -> host: RESULT (22), payload:
//   status u8 (0 ok, 1 out of gas, 2 fault) | 3 pad | used gas u64 | action 8 bytes
//   | error length u32 | log length u32 | error UTF-8 | log UTF-8
//
// A bot is a script (TypeScript types allowed) defining `decide(state)` and optionally
// `start(game)`; `log(text)` leaves diagnostic text. Inside the context: no require, no
// process, no eval or new Function, no import(), `Date` and `performance.now()` advance with
// the gas spent, `Math.random()` is seeded from the game, time is UTC and the locale en-US
// (see sandbox.mjs for the full list).
import { appendFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { compile, InstrumentError, load, plain } from './sandbox.mjs';
import { readStart, readState } from '../../sdk/ts/src/protocol.ts';

const OPEN = 20, START = 1, STATE = 2, RESULT = 22, CLOSE = 23, PROBE = 24;
const OK = 0, FAULT = 2;
// Set RICO_RECORD to a directory to save every START and STATE frame this worker receives
// (for bench.mjs, which replays real games to measure the meter's overhead).
const RECORD = process.env.RICO_RECORD ? join(process.env.RICO_RECORD, `${process.pid}.bin`) : null;

const slots = new Map(); // slot -> { opts, entry }

function call(slot, kind, msg, gas) {
  // No per-call timeout here: a timed vm call costs a watchdog thread per call (about
  // 200 microseconds). The host enforces a wall-clock limit on every reply instead.
  return slots.get(slot).entry(kind, plain(msg), gas);
}

function result(status, used, action, error, log) {
  const err = Buffer.from(error || '', 'utf8');
  const lg = Buffer.from(log || '', 'utf8');
  const b = Buffer.alloc(28 + err.length + lg.length);
  b.writeUInt8(status, 0);
  b.writeBigUInt64LE(BigInt(Math.max(0, Math.round(used))), 4);
  if (action) {
    b.writeInt16LE(Math.max(-32768, Math.min(32767, action[0])), 12);
    b.writeInt16LE(Math.max(-32768, Math.min(32767, action[1])), 14);
    b.writeUInt8(action[2], 16);
    b.writeUInt8(action[3], 17);
  }
  b.writeUInt32LE(err.length, 20);
  b.writeUInt32LE(lg.length, 24);
  err.copy(b, 28);
  lg.copy(b, 28 + err.length);
  return b;
}

function record(kind, slot, payload) {
  const head = Buffer.alloc(12);
  head.writeUInt32LE(payload.length, 0);
  head.writeUInt32LE(kind, 4);
  head.writeUInt32LE(slot, 8);
  appendFileSync(RECORD, Buffer.concat([head, payload]));
}

function handle(kind, slot, payload) {
  if (RECORD && (kind === START || kind === STATE)) record(kind, slot, payload);
  try {
    if (kind === PROBE) {
      const p = process.permission;
      return result(OK, 0, null, '', JSON.stringify({ permission: !!p, readTemp: p ? p.has('fs.read', tmpdir()) : true, childProcess: p ? p.has('child') : true }));
    }
    if (kind === OPEN) {
      const opts = JSON.parse(payload.toString('utf8'));
      compile(opts.path, { source: opts.source }); // compile errors are reported here, before the game
      slots.set(slot, { opts, entry: null });
      return result(OK, 0);
    }
    const s = slots.get(slot);
    if (!s) return result(FAULT, 0, null, `slot ${slot} is not open`);
    const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
    if (kind === START) {
      const game = readStart(view);
      s.entry = load(s.opts.path, s.opts, game, { source: s.opts.source });
      const r = call(slot, 'start', game, s.opts.gasStart);
      return result(r[0], r[1], null, '', r[6]);
    }
    if (kind === STATE) {
      if (!s.entry) return result(FAULT, 0, null, 'state before start');
      const st = readState(view);
      st.tanks = st.tanks.slice(0, st.players);
      st.bullets = st.bullets.slice(0, st.bulletCount);
      const r = call(slot, 'decide', st, s.opts.gasDecide);
      return result(r[0], r[1], [r[2], r[3], r[4], r[5]], '', r[6]);
    }
    return result(FAULT, 0, null, `unknown request ${kind}`);
  } catch (e) {
    const what = e instanceof InstrumentError ? e.message : (e && e.stack) || String(e);
    return result(FAULT, 0, null, String(what).slice(0, 2000));
  }
}

// ---- framing over stdin / stdout -------------------------------------------------------------
let pending = Buffer.alloc(0);
process.stdin.on('data', (chunk) => {
  pending = pending.length ? Buffer.concat([pending, chunk]) : chunk;
  const out = [];
  while (pending.length >= 12) {
    const len = pending.readUInt32LE(0);
    if (pending.length < 12 + len) break;
    const kind = pending.readUInt32LE(4), slot = pending.readUInt32LE(8);
    const payload = Buffer.from(pending.subarray(12, 12 + len));
    pending = pending.subarray(12 + len);
    if (kind === CLOSE) { slots.delete(slot); continue; }
    const body = handle(kind, slot, payload);
    const head = Buffer.alloc(12);
    head.writeUInt32LE(body.length, 0);
    head.writeUInt32LE(RESULT, 4);
    head.writeUInt32LE(slot, 8);
    out.push(head, body);
  }
  if (out.length) process.stdout.write(Buffer.concat(out));
});
process.stdin.on('end', () => process.exit(0));
// A promise a bot rejected and never handled (its callbacks never run: microtasks only
// drain after a script, and a bot is called, not evaluated) must not take the worker down.
process.on('unhandledRejection', () => {});
