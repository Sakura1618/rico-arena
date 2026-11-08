// Stress bot for season timing: drives toward the nearest enemy, fires on a timer, and
// spends about 90% of the announced decision budget, in real time on the reference machine,
// every decision. A round fills a 4 KB typed array (native code, which the gas meter prices
// as one call) and takes one step of a multiply chain: about 40 ns and 24 gas, so 0.9 ms
// uses about 36% of the season's gas budget. A pure arithmetic loop would run out of gas
// first (about 3,700 gas per microsecond against the season's 1,500).

interface Tank { x: number; y: number; angle: number; alive: number; side: number }
interface View { tick: number; phase: number; tanks: Tank[] }

const ROUNDS_PER_US = 25; // reference machine, measured in M4 (runtime/js/bench.mjs)
const SHARE_PERCENT = 90;
let seat = 0;
let side = 0;
let rounds = 0;
let x = 1;
const buf = new Int32Array(1024);

function start(game: { seat: number; side: number; decideBudgetUs: number }): void {
  seat = game.seat;
  side = game.side;
  rounds = Math.floor((game.decideBudgetUs * ROUNDS_PER_US * SHARE_PERCENT) / 100);
}

function decide(s: View) {
  for (let i = 0; i < rounds; i++) {
    buf.fill(x);
    x = (Math.imul(buf[i & 1023], 1664525) + 1013904223) | 0;
  }
  const me = s.tanks[seat];
  if (!me.alive || s.phase === rico.Phase.COUNTDOWN) return { move: 0, turn: 0 };
  let target: Tank | null = null;
  let best = 0;
  for (let i = 0; i < s.tanks.length; i++) {
    const t = s.tanks[i];
    if (i === seat || !t.alive || t.side === side) continue;
    const d = (t.x - me.x) ** 2 + (t.y - me.y) ** 2;
    if (target === null || d < best) {
      target = t;
      best = d;
    }
  }
  if (target === null) return { move: 0, turn: 0 };
  const A = rico.params.ANGLE_UNITS;
  let err = (Math.atan2(target.y - me.y, target.x - me.x) / (2 * Math.PI)) * A - me.angle;
  err %= A;
  if (err > A / 2) err -= A;
  if (err < -A / 2) err += A;
  return {
    move: Math.abs(err) < 8000 ? 1024 : 0,
    turn: Math.max(-1024, Math.min(1024, Math.trunc(err / 2))),
    fire: s.tick % 90 === 0 && Math.abs(err) < 2000,
  };
}
