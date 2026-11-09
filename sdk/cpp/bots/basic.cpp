// Baseline bot v1, C++ edition. Same strategy as sdk/rust/basic-bot:
// 1. dodge the most imminent bullet whose straight path passes within reach;
// 2. with a clear line to the nearest enemy (by path distance), aim, fire with at most two
//    own bullets in flight, and keep a middle distance;
// 3. otherwise drive along the shortest grid path toward it;
// 4. back out for a moment when it made no progress.
#include "rico_bot.h"

using namespace rico;
namespace P = rico::params;

namespace {

constexpr double CELL = P::CELL;
constexpr double FULL = 1024;
constexpr double TURN_PER_DECISION = double(P::AI_DECISION_TICKS) * P::TANK_TURN_RATE;
constexpr double ANGLE = P::ANGLE_UNITS;
constexpr double DANGER = P::TANK_HALF_LENGTH + P::BULLET_RADIUS + CELL / 20;
constexpr double HORIZON = 45;
constexpr int FIRE_GAP = 15;
constexpr int MAX_IN_FLIGHT = 2;
constexpr double NEAR = 1.5 * CELL, FAR = 3 * CELL;
constexpr int STUCK_WINDOW = 20, UNSTICK = 10;
constexpr double STUCK_DIST = CELL / 6;
constexpr int DC[4] = {1, 0, -1, 0}, DR[4] = {0, 1, 0, -1};
constexpr int GRID = MAX_COLS * MAX_ROWS;

}  // namespace

class Basic {
  int cols = 0, rows = 0, seat = 0, side = 0;
  uint32_t active[MAX_ROWS] = {}, hwall[MAX_ROWS + 1] = {}, vwall[MAX_ROWS] = {};
  int fire_wait = 0, window = 0, unstick = 0, flips = 0;
  double anchor_x = 0, anchor_y = 0;
  uint8_t dist[GRID] = {}, toward[GRID] = {};
  int queue[GRID] = {};

  bool cell_on(int c, int r) const { return c >= 0 && r >= 0 && c < cols && r < rows && (active[r] >> c) & 1; }
  bool hw(int r, int c) const { return (hwall[r] >> c) & 1; }
  bool vw(int r, int c) const { return (vwall[r] >> c) & 1; }
  void cell_at(double x, double y, int& c, int& r) const {
    c = clamp((int)floor(x / CELL), 0, cols - 1);
    r = clamp((int)floor(y / CELL), 0, rows - 1);
  }
  bool open(int c, int r, int d) const {
    switch (d) {
      case 0: return cell_on(c + 1, r) && !vw(r, c + 1);
      case 1: return cell_on(c, r + 1) && !hw(r + 1, c);
      case 2: return cell_on(c - 1, r) && !vw(r, c);
      default: return cell_on(c, r - 1) && !hw(r, c);
    }
  }
  void bfs(int c0, int r0, uint8_t* out) {
    for (int i = 0; i < GRID; i++) out[i] = 255;
    int head = 0, tail = 0;
    out[r0 * cols + c0] = 0;
    queue[tail++] = r0 * cols + c0;
    while (head < tail) {
      int i = queue[head++], c = i % cols, r = i / cols;
      for (int d = 0; d < 4; d++) {
        int nc = c + DC[d], nr = r + DR[d];
        if (open(c, r, d) && out[nr * cols + nc] == 255) {
          out[nr * cols + nc] = out[i] + 1;
          queue[tail++] = nr * cols + nc;
        }
      }
    }
  }
  // Approximate straight-line visibility: three parallel rays, a wall check at every cell change.
  // It can miss a wall end that a bullet would clip, so this bot sometimes shoots into a corner and
  // is hit by its own rebound; the Rust SDK has the kernel's exact test (los::clear).
  bool clear(double x0, double y0, double x1, double y1, double radius) const {
    double len = hypot(x1 - x0, y1 - y0);
    if (len == 0) return true;
    double nx = -(y1 - y0) / len * radius, ny = (x1 - x0) / len * radius;
    int steps = (int)(len / (CELL / 16)) + 1;
    for (int k = -1; k <= 1; k++) {
      int pc, pr;
      cell_at(x0 + k * nx, y0 + k * ny, pc, pr);
      for (int i = 1; i <= steps; i++) {
        double t = (double)i / steps;
        int c, r;
        cell_at(x0 + (x1 - x0) * t + k * nx, y0 + (y1 - y0) * t + k * ny, c, r);
        if (c != pc && r != pr) {
          bool via_c = !vw(pr, max(c, pc)) && !hw(max(r, pr), c);
          bool via_r = !hw(max(r, pr), pc) && !vw(r, max(c, pc));
          if (!via_c || !via_r) return false;
        } else if (c != pc) {
          if (vw(r, max(c, pc))) return false;
        } else if (r != pr) {
          if (hw(max(r, pr), c)) return false;
        }
        pc = c;
        pr = r;
      }
    }
    return true;
  }
  static double angle_to(double dx, double dy) { return atan2(dy, dx) / (2 * PI) * ANGLE; }
  static double diff(double a, double b) {
    double d = a - b;
    d -= trunc(d / ANGLE) * ANGLE;
    if (d > ANGLE / 2) d -= ANGLE;
    if (d < -ANGLE / 2) d += ANGLE;
    return d;
  }
  static double turn_toward(double err) { return clamp(err * FULL / TURN_PER_DECISION, -FULL, FULL); }

  bool dodge(const Tank& me, const State& s, Action& out) const {
    bool found = false;
    double bt = 0, qx = 0, qy = 0, bvx = 0, bvy = 0;
    for (int k = 0; k < s.bullet_count; k++) {
      const Bullet& b = s.bullets[k];
      if (b.owner == seat && !b.armed) continue;
      double px = (double)b.x - me.x, py = (double)b.y - me.y;
      double vv = (double)b.vx * b.vx + (double)b.vy * b.vy, pv = px * b.vx + py * b.vy;
      if (vv == 0 || pv >= 0) continue;
      double t = -pv / vv;
      double x = px + b.vx * t, y = py + b.vy * t;
      if (t > HORIZON || x * x + y * y >= DANGER * DANGER) continue;
      if (!clear(b.x, b.y, me.x, me.y, P::BULLET_RADIUS)) continue;
      if (!found || t < bt) { found = true; bt = t; qx = x; qy = y; bvx = b.vx; bvy = b.vy; }
    }
    if (!found) return false;
    double wx = -qx, wy = -qy;
    if (wx * wx + wy * wy < (CELL / 32) * (CELL / 32)) { wx = -bvy; wy = bvx; }
    double want = angle_to(wx, wy);
    double ahead = diff(want, me.angle), behind = diff(want + ANGLE / 2, me.angle);
    out = fabs(ahead) <= fabs(behind) ? act(fabs(ahead) < 12000 ? FULL : 0, turn_toward(ahead))
                                      : act(fabs(behind) < 12000 ? -FULL : 0, turn_toward(behind));
    return true;
  }

  bool stuck(const Tank& me, bool wanted) {
    if (unstick > 0) { unstick--; return true; }
    if (++window >= STUCK_WINDOW) {
      if (wanted && hypot(me.x - anchor_x, me.y - anchor_y) < STUCK_DIST) { unstick = UNSTICK; flips++; }
      window = 0;
      anchor_x = me.x;
      anchor_y = me.y;
    }
    return false;
  }

 public:
  void start(const Start& game) {
    cols = game.cols; rows = game.rows; seat = game.seat; side = game.side;
    for (uint32_t r = 0; r < MAX_ROWS; r++) { active[r] = game.active[r]; vwall[r] = game.vwall[r]; }
    for (uint32_t r = 0; r <= MAX_ROWS; r++) hwall[r] = game.hwall[r];
  }

  Action decide(const State& s) {
    const Tank& me = s.tanks[seat];
    if (!me.alive || s.phase == phase::COUNTDOWN || s.phase == phase::OVER) return act(0, 0);
    if (fire_wait > 0) fire_wait--;
    Action evade;
    if (dodge(me, s, evade)) return evade;

    int hc, hr;
    cell_at(me.x, me.y, hc, hr);
    bfs(hc, hr, dist);
    int target = -1, key_path = 1 << 30;
    double key_dist = 0;
    for (int i = 0; i < s.players; i++) {
      const Tank& t = s.tanks[i];
      if (i == seat || !t.alive || t.side == side) continue;
      int c, r;
      cell_at(t.x, t.y, c, r);
      int path = dist[r * cols + c];
      double d2 = ((double)t.x - me.x) * ((double)t.x - me.x) + ((double)t.y - me.y) * ((double)t.y - me.y);
      if (path < key_path || (path == key_path && d2 < key_dist)) { key_path = path; key_dist = d2; target = i; }
    }
    if (target < 0) { stuck(me, false); return act(0, 0); }
    const Tank& t = s.tanks[target];
    if (stuck(me, true)) return act(-FULL, flips % 2 == 0 ? FULL : -FULL);

    if (clear(me.x, me.y, t.x, t.y, P::BULLET_RADIUS)) {
      double err = diff(angle_to((double)t.x - me.x, (double)t.y - me.y), me.angle);
      double d = max(1.0, sqrt(key_dist));
      double tolerance = clamp(P::TANK_HALF_WIDTH / d * (ANGLE / (2 * PI)), 150.0, 3000.0);
      int own = 0;
      for (int k = 0; k < s.bullet_count; k++) own += s.bullets[k].owner == seat;
      bool fire = fabs(err) <= tolerance && own < MAX_IN_FLIGHT && fire_wait == 0;
      if (fire) fire_wait = FIRE_GAP;
      return act(d > FAR ? FULL : d < NEAR ? -FULL : 0, turn_toward(err), fire);
    }

    int tc, tr;
    cell_at(t.x, t.y, tc, tr);
    bfs(tc, tr, toward);
    double gx = t.x, gy = t.y;
    int h = toward[hr * cols + hc];
    if (h > 0 && h < 255) {
      for (int d = 0; d < 4; d++) {
        int nc = hc + DC[d], nr = hr + DR[d];
        if (open(hc, hr, d) && toward[nr * cols + nc] == h - 1) {
          gx = nc * CELL + CELL / 2;
          gy = nr * CELL + CELL / 2;
          break;
        }
      }
    }
    double err = diff(angle_to(gx - me.x, gy - me.y), me.angle);
    return act(fabs(err) < 6000 ? FULL : fabs(err) < 12000 ? FULL / 2 : 0, turn_toward(err));
  }
};

RICO_BOT(Basic)
