// Stress bot for season timing: drives toward the nearest enemy, fires on a timer, and
// spends about 90% of the announced decision budget, in real time on the reference machine,
// every decision (a dependent multiply-add chain measured at ROUNDS_PER_US). The multiplier
// is read through a volatile, so clang cannot fold steps of the chain together.
#include "rico_bot.h"

using namespace rico;

namespace {
constexpr uint64_t ROUNDS_PER_US = 1250;  // reference machine, see docs/reports/m4.md
constexpr uint64_t SHARE_PERCENT = 90;
volatile uint32_t kMultiplier = 1664525u;
}  // namespace

class Busy {
  int seat = 0, side = 0;
  uint64_t rounds = 0;
  uint32_t x = 1, mul = 0;

 public:
  void start(const Start& game) {
    seat = game.seat;
    side = game.side;
    rounds = (uint64_t)game.decide_budget_us * ROUNDS_PER_US * SHARE_PERCENT / 100;
    x = (uint32_t)game.seed | 1;
    mul = kMultiplier;
  }

  Action decide(const State& s) {
    volatile uint32_t sink = 0;
    for (uint64_t i = 0; i < rounds; i++) x = x * mul + 1013904223u;
    sink = x;
    (void)sink;
    const Tank& me = s.tanks[seat];
    if (!me.alive || s.phase == phase::COUNTDOWN) return act(0, 0);
    int target = -1;
    double best = 0;
    for (int i = 0; i < s.players; i++) {
      const Tank& t = s.tanks[i];
      if (i == seat || !t.alive || t.side == side) continue;
      double dx = (double)t.x - me.x, dy = (double)t.y - me.y, d = dx * dx + dy * dy;
      if (target < 0 || d < best) { target = i; best = d; }
    }
    if (target < 0) return act(0, 0);
    const Tank& t = s.tanks[target];
    double want = atan2((double)t.y - me.y, (double)t.x - me.x) / (2 * PI) * params::ANGLE_UNITS;
    double err = want - me.angle;
    err -= trunc(err / params::ANGLE_UNITS) * params::ANGLE_UNITS;
    if (err > params::ANGLE_UNITS / 2) err -= params::ANGLE_UNITS;
    if (err < -params::ANGLE_UNITS / 2) err += params::ANGLE_UNITS;
    bool fire = s.tick % 90 == 0 && fabs(err) < 2000;
    return act(fabs(err) < 8000 ? 1024 : 0, err / 2, fire);
  }
};

RICO_BOT(Busy)
