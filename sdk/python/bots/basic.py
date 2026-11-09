"""Baseline bot v1, Python edition. Same strategy as sdk/rust/basic-bot:

1. dodge the most imminent bullet whose straight path passes within reach;
2. with a clear line to the nearest enemy (by path distance), aim, fire with at most two
   own bullets in flight, and keep a middle distance;
3. otherwise drive along the shortest grid path toward it;
4. back out for a moment when it made no progress.
"""

import math
from collections import deque

from rico_bot import Phase, act, params as P

CELL = P.CELL
FULL = 1024
TURN_PER_DECISION = P.AI_DECISION_TICKS * P.TANK_TURN_RATE
ANGLE = P.ANGLE_UNITS
DANGER = P.TANK_HALF_LENGTH + P.BULLET_RADIUS + CELL / 20
HORIZON = 45
FIRE_GAP = 15
MAX_IN_FLIGHT = 2
NEAR, FAR = 1.5 * CELL, 3 * CELL
STUCK_WINDOW, STUCK_DIST, UNSTICK = 20, CELL / 6, 10
DIRS = ((1, 0), (0, 1), (-1, 0), (0, -1))

g = {}  # the game's map and seat
mem = {"fire_wait": 0, "window": 0, "anchor": (0, 0), "unstick": 0, "flips": 0}


def start(game):
    g.update(cols=game.cols, rows=game.rows, seat=game.seat, side=game.side,
             active=game.active, hwall=game.hwall, vwall=game.vwall)


def cell_on(c, r):
    return 0 <= c < g["cols"] and 0 <= r < g["rows"] and (g["active"][r] >> c) & 1 == 1


def hwall(r, c):
    return (g["hwall"][r] >> c) & 1 == 1


def vwall(r, c):
    return (g["vwall"][r] >> c) & 1 == 1


def cell_at(x, y):
    return (min(g["cols"] - 1, max(0, int(x // CELL))), min(g["rows"] - 1, max(0, int(y // CELL))))


def is_open(c, r, d):
    if d == 0:
        return cell_on(c + 1, r) and not vwall(r, c + 1)
    if d == 1:
        return cell_on(c, r + 1) and not hwall(r + 1, c)
    if d == 2:
        return cell_on(c - 1, r) and not vwall(r, c)
    return cell_on(c, r - 1) and not hwall(r, c)


def bfs(start_cell):
    cols = g["cols"]
    dist = [255] * (cols * g["rows"])
    dist[start_cell[1] * cols + start_cell[0]] = 0
    queue = deque([start_cell])
    while queue:
        c, r = queue.popleft()
        for d, (dc, dr) in enumerate(DIRS):
            nc, nr = c + dc, r + dr
            if is_open(c, r, d) and dist[nr * cols + nc] == 255:
                dist[nr * cols + nc] = dist[r * cols + c] + 1
                queue.append((nc, nr))
    return dist


def clear(x0, y0, x1, y1, radius):
    """Approximate straight-line visibility: three parallel rays, a wall check at every cell change.

    It can miss a wall end that a bullet would clip, so this bot sometimes shoots into a corner
    and is hit by its own rebound; the Rust SDK has the kernel's exact test (``los::clear``)."""
    length = math.hypot(x1 - x0, y1 - y0)
    if length == 0:
        return True
    nx, ny = -(y1 - y0) / length * radius, (x1 - x0) / length * radius
    steps = math.ceil(length / (CELL / 16))
    for k in (-1, 0, 1):
        pc, pr = cell_at(x0 + k * nx, y0 + k * ny)
        for i in range(1, steps + 1):
            t = i / steps
            c, r = cell_at(x0 + (x1 - x0) * t + k * nx, y0 + (y1 - y0) * t + k * ny)
            if c != pc and r != pr:
                via_c = not vwall(pr, max(c, pc)) and not hwall(max(r, pr), c)
                via_r = not hwall(max(r, pr), pc) and not vwall(r, max(c, pc))
                if not (via_c and via_r):
                    return False
            elif c != pc:
                if vwall(r, max(c, pc)):
                    return False
            elif r != pr:
                if hwall(max(r, pr), c):
                    return False
            pc, pr = c, r
    return True


def angle_to(dx, dy):
    return math.atan2(dy, dx) / (2 * math.pi) * ANGLE


def diff(a, b):
    d = math.fmod(a - b, ANGLE)
    if d > ANGLE / 2:
        d -= ANGLE
    if d < -ANGLE / 2:
        d += ANGLE
    return d


def turn_toward(err):
    return max(-FULL, min(FULL, int(err * FULL / TURN_PER_DECISION)))


def dodge(me, bullets):
    best = None
    for b in bullets:
        if b.owner == g["seat"] and not b.armed:
            continue
        px, py = b.x - me.x, b.y - me.y
        vv, pv = b.vx * b.vx + b.vy * b.vy, px * b.vx + py * b.vy
        if vv == 0 or pv >= 0:
            continue
        t = -pv / vv
        qx, qy = px + b.vx * t, py + b.vy * t
        if t > HORIZON or qx * qx + qy * qy >= DANGER * DANGER:
            continue
        if not clear(b.x, b.y, me.x, me.y, P.BULLET_RADIUS):
            continue
        if best is None or t < best[0]:
            best = (t, qx, qy, b.vx, b.vy)
    if best is None:
        return None
    wx, wy = -best[1], -best[2]
    if wx * wx + wy * wy < (CELL / 32) ** 2:
        wx, wy = -best[4], best[3]
    want = angle_to(wx, wy)
    ahead, behind = diff(want, me.angle), diff(want + ANGLE / 2, me.angle)
    if abs(ahead) <= abs(behind):
        return act(FULL if abs(ahead) < 12000 else 0, turn_toward(ahead))
    return act(-FULL if abs(behind) < 12000 else 0, turn_toward(behind))


def stuck(me, wanted):
    if mem["unstick"] > 0:
        mem["unstick"] -= 1
        return True
    mem["window"] += 1
    if mem["window"] >= STUCK_WINDOW:
        ax, ay = mem["anchor"]
        if wanted and math.hypot(me.x - ax, me.y - ay) < STUCK_DIST:
            mem["unstick"] = UNSTICK
            mem["flips"] += 1
        mem["window"] = 0
        mem["anchor"] = (me.x, me.y)
    return False


def decide(s):
    seat, cols = g["seat"], g["cols"]
    me = s.tanks[seat]
    if not me.alive or s.phase in (Phase.COUNTDOWN, Phase.OVER):
        return act()
    mem["fire_wait"] = max(0, mem["fire_wait"] - 1)
    evade = dodge(me, s.bullets)
    if evade is not None:
        return evade

    here = cell_at(me.x, me.y)
    dist = bfs(here)
    target, key = None, None
    for i, t in enumerate(s.tanks):
        if i == seat or not t.alive or t.side == g["side"]:
            continue
        c, r = cell_at(t.x, t.y)
        k = (dist[r * cols + c], (t.x - me.x) ** 2 + (t.y - me.y) ** 2)
        if key is None or k < key:
            target, key = i, k
    if target is None:
        stuck(me, False)
        return act()
    t = s.tanks[target]
    if stuck(me, True):
        return act(-FULL, FULL if mem["flips"] % 2 == 0 else -FULL)

    if clear(me.x, me.y, t.x, t.y, P.BULLET_RADIUS):
        err = diff(angle_to(t.x - me.x, t.y - me.y), me.angle)
        d = max(1.0, math.sqrt(key[1]))
        tolerance = min(3000, max(150, P.TANK_HALF_WIDTH / d * ANGLE / (2 * math.pi)))
        own = sum(1 for b in s.bullets if b.owner == seat)
        fire = abs(err) <= tolerance and own < MAX_IN_FLIGHT and mem["fire_wait"] == 0
        if fire:
            mem["fire_wait"] = FIRE_GAP
        return act(FULL if d > FAR else -FULL if d < NEAR else 0, turn_toward(err), fire)

    toward = bfs(cell_at(t.x, t.y))
    gx, gy = t.x, t.y
    h = toward[here[1] * cols + here[0]]
    if 0 < h < 255:
        for d, (dc, dr) in enumerate(DIRS):
            nc, nr = here[0] + dc, here[1] + dr
            if is_open(here[0], here[1], d) and toward[nr * cols + nc] == h - 1:
                gx, gy = nc * CELL + CELL / 2, nr * CELL + CELL / 2
                break
    err = diff(angle_to(gx - me.x, gy - me.y), me.angle)
    return act(FULL if abs(err) < 6000 else FULL // 2 if abs(err) < 12000 else 0, turn_toward(err))
