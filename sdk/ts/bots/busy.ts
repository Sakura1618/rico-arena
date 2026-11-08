// Stress bot for season timing: drives toward the nearest enemy, fires on a timer, and
// spends about 90% of the announced decision budget, in real time on the reference machine,
// every decision (a dependent multiply chain measured at ROUNDS_PER_US).

interface Tank { x: number; y: number; angle: number; alive: number; side: number }
interface View { tick: number; phase: number; tanks: Tank[] }

const ROUNDS_PER_US = 120; // reference machine, see docs/reports/m4.md
const SHARE_PERCENT = 90;
let seat = 0;
let side = 0;
let rounds = 0;
let x = 1;

function start(game: { seat: number; side: number; decideBudgetUs: number }): void {
  seat = game.seat;
  side = game.side;
  rounds = Math.floor((game.decideBudgetUs * ROUNDS_PER_US * SHARE_PERCENT) / 100);
}

function decide(s: View) {
  for (let i = 0; i < rounds; i++) x = (Math.imul(x, 1664525) + 1013904223) | 0;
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
