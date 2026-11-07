// Stand-in for a search-heavy bot: maze flood fill, ricochet rollouts, candidate scoring.
const COLS = 13, ROWS = 8, CELL = 96;
const cells = COLS * ROWS;
const dist = new Int32Array(cells);
const queue = new Int32Array(cells);

function makeWalls(seed) {
  const walls = new Uint8Array(cells);
  let x = seed | 1;
  for (let i = 0; i < cells; i++) {
    x ^= x << 13; x ^= x >>> 17; x ^= x << 5;
    walls[i] = x & 15 & (x >>> 4);
  }
  return walls;
}

function flood(walls, start) {
  dist.fill(-1);
  let head = 0, tail = 0;
  queue[tail++] = start;
  dist[start] = 0;
  while (head < tail) {
    const c = queue[head++], r = (c / COLS) | 0, q = c - r * COLS, w = walls[c];
    if (!(w & 1) && r > 0 && dist[c - COLS] < 0) { dist[c - COLS] = dist[c] + 1; queue[tail++] = c - COLS; }
    if (!(w & 2) && q < COLS - 1 && dist[c + 1] < 0) { dist[c + 1] = dist[c] + 1; queue[tail++] = c + 1; }
    if (!(w & 4) && r < ROWS - 1 && dist[c + COLS] < 0) { dist[c + COLS] = dist[c] + 1; queue[tail++] = c + COLS; }
    if (!(w & 8) && q > 0 && dist[c - 1] < 0) { dist[c - 1] = dist[c] + 1; queue[tail++] = c - 1; }
  }
  return tail;
}

function rollout(walls, x, y, angle, steps) {
  let vx = Math.cos(angle) * 3, vy = Math.sin(angle) * 3, bounces = 0;
  for (let i = 0; i < steps; i++) {
    x += vx; y += vy;
    if (x < 0 || x > COLS * CELL) { vx = -vx; bounces++; }
    if (y < 0 || y > ROWS * CELL) { vy = -vy; bounces++; }
    const c = ((y / CELL) | 0) * COLS + ((x / CELL) | 0);
    if (c >= 0 && c < cells && (walls[c] & 3) === 3 && (i & 7) === 0) { vx = -vx; bounces++; }
  }
  return { x, y, bounces };
}

module.exports = {
  update(state) {
    const walls = makeWalls(state.tick + 1);
    let best = -Infinity, bestTurn = 0;
    for (let k = 0; k < 24; k++) {
      flood(walls, (state.tick + k * 7) % cells);
      const candidates = [];
      for (let a = 0; a < 16; a++) {
        const r = rollout(walls, state.x, state.y, state.angle + a * 0.39, 120);
        candidates.push({ a, score: r.bounces * 0.5 - Math.hypot(r.x - state.ex, r.y - state.ey) * 0.01 });
      }
      candidates.sort((p, q) => q.score - p.score);
      if (candidates[0].score > best) { best = candidates[0].score; bestTurn = candidates[0].a; }
    }
    return { move: 1, turn: bestTurn / 16 - 0.5, fire: best > 0, special: false };
  },
};
