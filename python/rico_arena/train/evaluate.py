"""Evaluate a policy against the built-in bot.

Seeds come in pairs with the seats swapped (fairness rule "成对比赛"): env 2k and 2k+1 play
the same match seed, the policy in seat 0 in one and seat 1 in the other, and every env
counts the same number of rounds, so both seats see exactly the same maps.

    python -m rico_arena.train.evaluate runs/duel/best.pt --rounds 10000
"""

from __future__ import annotations

import argparse
import json
import math

import numpy as np
import torch

from .. import CONTROL_BOT, CONTROL_EXTERNAL, VecArena, versions
from .policy import ActionCodec, Policy, load, sample


def wilson(wins: int, n: int, z: float = 1.96) -> tuple[float, float]:
    if n == 0:
        return 0.0, 1.0
    p = wins / n
    d = 1 + z * z / n
    c = p + z * z / (2 * n)
    r = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n))
    return (c - r) / d, (c + r) / d


@torch.no_grad()
def play_vs_bot(
    policy: Policy,
    device,
    mode: str = "duel",
    rounds: int = 2048,
    envs: int = 512,
    seed: int = 0,
    symmetric: bool = True,
    greedy: bool = False,
    weapons: bool = False,
) -> dict:
    was_training = policy.training
    policy.eval()
    env = VecArena(mode, envs, seed=seed, symmetric=symmetric, weapons=weapons)
    n = env.players
    rng = np.random.default_rng(seed)
    for k in range(0, envs, n):
        s = int(rng.integers(0, 2**63))
        for j in range(k, min(k + n, envs)):
            env.env.reset_env(j, s)
    seat = np.arange(envs) % n
    learner = np.arange(envs) * n + seat
    env.control[:] = CONTROL_BOT
    env.control[learner] = CONTROL_EXTERNAL
    env.reset()
    per_env = math.ceil(rounds / envs)
    counted = np.zeros(envs, np.int64)
    scores, lengths = [], []
    codec = ActionCodec(device)
    while counted.min() < per_env:
        o = torch.from_numpy(env.obs[learner]).to(device)
        with torch.autocast(device.type, dtype=torch.bfloat16, enabled=device.type == "cuda"):
            logits, _ = policy(o)
        a, _ = sample(logits, greedy)
        env.actions[learner] = codec(a).cpu().numpy()
        env.step()
        for e in np.flatnonzero(env.info[:, 0]):
            if counted[e] >= per_env:
                continue
            counted[e] += 1
            outcome = int(env.info[e, 1])  # a side: the seat, or the team in teams mode
            scores.append(0.5 if outcome < 0 else float(outcome == env.sides[seat[e]]))
            lengths.append(int(env.info[e, 2]))
    if was_training:
        policy.train()
    s = np.asarray(scores)
    wins = int((s == 1.0).sum())
    lo, hi = wilson(wins, len(s))
    return {
        "rounds": len(s),
        "win": round(wins / len(s), 4),
        "draw": round(float((s == 0.5).mean()), 4),
        "loss": round(float((s == 0.0).mean()), 4),
        "win_ci95": [round(lo, 4), round(hi, 4)],
        "mean_decisions": round(float(np.mean(lengths)), 1),
        "symmetric": symmetric,
        "greedy": greedy,
        "weapons": weapons,
    }


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("checkpoint")
    p.add_argument("--mode", default="duel")
    p.add_argument("--rounds", type=int, default=10000)
    p.add_argument("--envs", type=int, default=1000)
    p.add_argument("--seed", type=int, default=20261108)
    p.add_argument("--device", default="cuda" if torch.cuda.is_available() else "cpu")
    p.add_argument("--weapons", action="store_true", help="crates and weapons on (rulebook v2)")
    args = p.parse_args()
    device = torch.device(args.device)
    policy = load(args.checkpoint, device)
    out = {"checkpoint": args.checkpoint, "versions": versions(), "results": []}
    for symmetric in (True, False):
        for greedy in (False, True):
            r = play_vs_bot(
                policy, device, args.mode, args.rounds, args.envs, args.seed, symmetric, greedy, args.weapons
            )
            out["results"].append(r)
            print(json.dumps(r), flush=True)
    return out


if __name__ == "__main__":
    main()
