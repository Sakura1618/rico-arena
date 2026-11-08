"""Stress bot for season timing: drives toward the nearest enemy, fires on a timer, and
spends about 90% of the announced decision budget in real time every decision."""

import math
import time

from rico_bot import Phase, act, params

SHARE = 0.9
g = {}


def start(game):
    g.update(seat=game.seat, side=game.side, spin_ns=int(game.decide_budget_us * 1000 * SHARE))


def decide(s):
    end = time.perf_counter_ns() + g["spin_ns"]
    while time.perf_counter_ns() < end:
        pass
    me = s.tanks[g["seat"]]
    if not me.alive or s.phase == Phase.COUNTDOWN:
        return act()
    enemies = [t for i, t in enumerate(s.tanks) if i != g["seat"] and t.alive and t.side != g["side"]]
    if not enemies:
        return act()
    t = min(enemies, key=lambda t: (t.x - me.x) ** 2 + (t.y - me.y) ** 2)
    a = params.ANGLE_UNITS
    err = math.fmod(math.atan2(t.y - me.y, t.x - me.x) / (2 * math.pi) * a - me.angle, a)
    if err > a / 2:
        err -= a
    if err < -a / 2:
        err += a
    return act(1024 if abs(err) < 8000 else 0, err / 2, s.tick % 90 == 0 and abs(err) < 2000)
