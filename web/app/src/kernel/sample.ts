// Plays a whole round between built-in bots as fast as the kernel runs, for a sample
// replay (offline demo, tests). Deathmatch rounds last at least 3,600 ticks of play.
import { MODES, type ModeName } from './game';
import { Kernel, PHASE } from './wasm';

let kernel: Promise<Kernel> | null = null;

export async function sampleReplay(mode: ModeName = 'dm4', seed?: bigint): Promise<{ bytes: Uint8Array; ticks: number; ms: number }> {
  const k = await (kernel ??= Kernel.load());
  const x = k.x;
  const m = MODES[mode];
  const s = seed ?? BigInt(Math.floor(Math.random() * 2 ** 48));
  k.put(Array.from({ length: m.players }, () => 'builtin@2').join('\n'));
  x.arena_labels();
  const t0 = performance.now();
  if (x.arena_new(m.code, m.players, 2, s) !== 0) throw new Error('invalid mode');
  let ticks = 0;
  while (ticks < 20_000) {
    for (let seat = 0; seat < m.players; seat++) x.arena_bot(seat);
    x.arena_step();
    ticks++;
    // the phase sits at offset 1 of the snapshot
    if (new Int32Array(x.memory.buffer, x.arena_snapshot(), 2)[1] === PHASE.over) break;
  }
  const len = x.arena_replay_bytes(0);
  return { bytes: k.out(len), ticks, ms: performance.now() - t0 };
}
