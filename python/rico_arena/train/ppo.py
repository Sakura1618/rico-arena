"""PPO self-play trainer.

Every environment is either a self-play game (the learner drives every seat) or a game
against an opponent from a pool: the built-in bot and frozen snapshots of the learner.
The opponent and the learner's seat are drawn per round, weighted toward the opponents the
learner scores worst against (prioritized fictitious self-play). One snapshot is active
per iteration, chosen the same way, so inference costs one extra forward pass however large
the pool grows; rounds already running against a snapshot continue against the next one.

    python -m rico_arena.train.ppo --run runs/duel --minutes 30

Throughput counts learner samples (one per learner-controlled seat per decision) over the
whole loop: environment steps, transfers, inference and the PPO update.
"""

from __future__ import annotations

import argparse
import copy
import json
import math
import os
import time

import numpy as np
import torch

from .. import CONTROL_BOT, CONTROL_EXTERNAL, OBS_DIM, VecArena, versions
from .policy import ActionCodec, Policy, evaluate, sample, save

SELF, BOT, SNAPSHOT = 0, 1, 2


class Pool:
    """Opponent pool: the built-in bot plus up to `size` learner snapshots."""

    def __init__(self, size: int, bot_min: float = 0.0):
        self.size = size
        self.bot_min = bot_min  # floor on the share of pool rounds played against the bot
        self.snapshots: list[dict] = []  # state dicts on the training device
        self.names: list[str] = []
        self.rate: list[float] = []  # learner's score per snapshot (win 1, draw 0.5), EMA
        self.bot_rate = 0.5
        self.active = -1

    def add(self, policy: Policy, name: str) -> None:
        if self.size <= 0:
            return
        if len(self.snapshots) >= self.size:
            for lst in (self.snapshots, self.names, self.rate):
                del lst[0]
            self.active -= 1
        self.snapshots.append({k: v.detach().clone() for k, v in policy.state_dict().items()})
        self.names.append(name)
        self.rate.append(0.5)

    @staticmethod
    def _weight(rate):
        return (1.0 - np.asarray(rate)) ** 2 + 0.02

    def choose_active(self, rng) -> int:
        if self.snapshots:
            w = self._weight(self.rate)
            self.active = int(rng.choice(len(self.snapshots), p=w / w.sum()))
        return self.active

    def opponent_odds(self) -> float:
        """Probability that a pool round is against the bot rather than the active snapshot."""
        if self.active < 0:
            return 1.0
        wb, ws = self._weight([self.bot_rate, self.rate[self.active]])
        return max(self.bot_min, float(wb / (wb + ws)))

    def record(self, kind: int, score: float, alpha: float = 0.01) -> None:
        if kind == BOT:
            self.bot_rate += alpha * (score - self.bot_rate)
        elif self.active >= 0:
            self.rate[self.active] += alpha * (score - self.rate[self.active])


class Inference:
    """Learner and active-snapshot forward passes over a full batch, optionally compiled."""

    def __init__(self, policy: Policy, device, compile_: bool):
        self.policy = policy
        self.frozen = copy.deepcopy(policy).eval()
        for p in self.frozen.parameters():
            p.requires_grad_(False)
        self.codec = ActionCodec(device)
        self.device = device
        amp = device.type == "cuda"

        def learner(obs):
            with torch.autocast(device.type, dtype=torch.bfloat16, enabled=amp):
                logits, value = self.policy(obs)
            a, logp = sample(logits)
            return a, logp, value

        def frozen(obs):
            with torch.autocast(device.type, dtype=torch.bfloat16, enabled=amp):
                logits, _ = self.frozen(obs)
            a, _ = sample(logits)
            return a

        if compile_:
            learner = torch.compile(learner, mode="reduce-overhead")
            frozen = torch.compile(frozen, mode="reduce-overhead")
        self.learner, self.frozen_fn = learner, frozen

    def load_snapshot(self, state: dict) -> None:
        with torch.no_grad():
            for k, v in self.frozen.state_dict().items():
                v.copy_(state[k])


class Half:
    """One batch of environments: pinned buffers, opponent assignment and rollout storage."""

    def __init__(self, args, envs: int, seed: int, device, pool: Pool, rng):
        self.device, self.pool, self.rng = device, pool, rng
        n = VecArena(args.mode, 1, threads=1).players
        A = envs * n
        pin = device.type == "cuda"

        def buf(shape, dtype):
            t = torch.zeros(shape, dtype=dtype)
            return t.pin_memory() if pin else t

        self.obs_t = buf((A, OBS_DIM), torch.float32)
        self.rew_t = buf((A,), torch.float32)
        self.done_t = buf((A,), torch.float32)
        self.act_t = buf((A, 3), torch.int16)
        self.learner_t = buf((A,), torch.float32)
        self.frozen_t = buf((A,), torch.bool)
        self.info = np.zeros((envs, 4), np.int32)
        self.env = VecArena(
            args.mode,
            envs,
            seed=seed,
            symmetric=args.symmetric,
            threads=args.threads,
            reward=args.reward,
            weapons=args.weapons,
            buffers={
                "obs": self.obs_t.numpy(),
                "rewards": self.rew_t.numpy(),
                "dones": self.done_t.numpy(),
                "actions": self.act_t.numpy(),
                "info": self.info,
            },
        )
        self.E, self.n, self.A = envs, n, A
        self.sides = self.env.sides  # seat -> side; outcomes name a side (a team in teams)
        self.learner = self.learner_t.numpy()
        self.frozen = self.frozen_t.numpy()
        self.selfplay = rng.random(envs) < args.self_play
        self.kind = np.where(self.selfplay, SELF, BOT)
        self.lseat = np.zeros(envs, np.int64)
        self.assign(np.arange(envs))
        T = args.horizon
        self.T = T
        # bf16 halves rollout memory on the GPU, where the update runs under bf16 autocast;
        # the CPU path has no autocast, so it keeps float32.
        store = torch.bfloat16 if device.type == "cuda" else torch.float32
        self.obs = torch.zeros((T, A, OBS_DIM), dtype=store, device=device)
        self.acts = torch.zeros((T, A, 3), dtype=torch.int64, device=device)
        self.logp = torch.zeros((T, A), device=device)
        self.val = torch.zeros((T, A), device=device)
        self.rew = torch.zeros((T, A), device=device)
        self.done = torch.zeros((T, A), device=device)
        self.mask = torch.zeros((T, A), device=device)
        self.env.reset()
        self.reset_stats()

    def reset_stats(self):
        self.stats = {"rounds": 0, "self_len": [], "bot": [], "snapshot": []}

    def assign(self, envs: np.ndarray) -> None:
        """Draws the next round's opponent and learner seat for the given envs."""
        if len(envs) == 0:
            return
        n = self.n
        pool_envs = envs[~self.selfplay[envs]]
        self.kind[pool_envs] = np.where(
            self.rng.random(len(pool_envs)) < self.pool.opponent_odds(), BOT, SNAPSHOT
        )
        self.lseat[pool_envs] = self.rng.integers(n, size=len(pool_envs))
        seats = (envs[:, None] * n + np.arange(n)).ravel()
        kind = np.repeat(self.kind[envs], n)
        mine = np.repeat(self.lseat[envs], n) == np.tile(np.arange(n), len(envs))
        learner = (kind == SELF) | mine
        self.learner[seats] = learner
        self.frozen[seats] = (kind == SNAPSHOT) & ~mine
        self.env.control[seats] = np.where((kind == BOT) & ~mine, CONTROL_BOT, CONTROL_EXTERNAL)

    @torch.no_grad()
    def act(self, t: int, inf: Inference, async_step: bool, use_frozen: bool) -> None:
        dev = self.device
        obs = self.obs_t.to(dev, non_blocking=True)
        mask = self.learner_t.to(dev, non_blocking=True)
        # Compiled graphs reuse their output memory: copy before the next call.
        a, logp, value = (x.clone() for x in inf.learner(obs))
        if use_frozen and self.frozen.any():
            frozen = self.frozen_t.to(dev, non_blocking=True)
            a = torch.where(frozen[:, None], inf.frozen_fn(obs), a)
        self.obs[t] = obs
        self.acts[t] = a
        self.logp[t] = logp
        self.val[t] = value
        self.mask[t] = mask
        self.act_t.copy_(inf.codec(a), non_blocking=True)
        if dev.type == "cuda":
            torch.cuda.current_stream().synchronize()
        if async_step:
            self.env.step_async()
        else:
            self.env.step()

    def collect(self, t: int, async_step: bool) -> None:
        if async_step:
            self.env.step_wait()
        self.rew[t] = self.rew_t.to(self.device, non_blocking=True)
        self.done[t] = self.done_t.to(self.device, non_blocking=True)
        ended = np.flatnonzero(self.info[:, 0])
        if len(ended) == 0:
            return
        self.stats["rounds"] += len(ended)
        outcome = self.info[ended, 1]
        kind = self.kind[ended]
        self.stats["self_len"].extend(self.info[ended[kind == SELF], 2].tolist())
        won = outcome == self.sides[self.lseat[ended]]
        score = np.where(outcome < 0, 0.5, won.astype(np.float64))
        for k, name in ((BOT, "bot"), (SNAPSHOT, "snapshot")):
            for s in score[kind == k]:
                self.pool.record(k, float(s))
            self.stats[name].extend(score[kind == k].tolist())
        self.assign(ended)

    @torch.no_grad()
    def bootstrap(self, inf: Inference) -> torch.Tensor:
        _, _, value = inf.learner(self.obs_t.to(self.device, non_blocking=True))
        return value.clone()

    def advantages(self, next_value, gamma, lam):
        adv = torch.zeros_like(self.rew)
        last = torch.zeros_like(next_value)
        for t in reversed(range(self.T)):
            nv = next_value if t == self.T - 1 else self.val[t + 1]
            nonterm = 1.0 - self.done[t]
            delta = self.rew[t] + gamma * nv * nonterm - self.val[t]
            last = delta + gamma * lam * nonterm * last
            adv[t] = last
        return adv


def train(args) -> dict:
    if not (args.minutes or args.iters):
        raise ValueError("give --minutes or --iters: the learning-rate schedule runs over that budget")
    torch.manual_seed(args.seed)
    rng = np.random.default_rng(args.seed)
    device = torch.device(args.device)
    torch.set_num_threads(1)  # the GPU does the work; leave the cores to the environments
    if device.type == "cuda":
        torch.backends.cuda.matmul.allow_tf32 = True
        torch.backends.cudnn.allow_tf32 = True
    os.makedirs(args.run, exist_ok=True)
    policy = Policy(hidden=args.hidden, layers=args.layers).to(device)
    if args.init:
        policy.load_state_dict(torch.load(args.init, map_location=device, weights_only=False)["state"])
    opt = torch.optim.Adam(policy.parameters(), lr=args.lr, eps=1e-5, fused=device.type == "cuda")
    compile_ = args.compile and device.type == "cuda"
    inf = Inference(policy, device, compile_)
    pool = Pool(args.pool_size, args.bot_min)
    halves_n = 2 if args.async_step else 1
    halves = [
        Half(args, args.envs // halves_n, args.seed * 2 + h + 1, device, pool, rng)
        for h in range(halves_n)
    ]
    log = open(os.path.join(args.run, "log.jsonl"), "a", encoding="utf-8")
    with open(os.path.join(args.run, "config.json"), "w", encoding="utf-8") as f:
        json.dump({"args": vars(args), "versions": versions()}, f, indent=2)

    budget = args.minutes * 60 if args.minutes else None
    total_samples, it, best = 0, 0, None
    start = time.perf_counter()
    while True:
        elapsed = time.perf_counter() - start
        if (args.iters and it >= args.iters) or (budget and elapsed >= budget):
            break
        frac = elapsed / budget if budget else it / max(1, args.iters)
        for g in opt.param_groups:
            g["lr"] = args.lr * max(args.lr_floor, 1.0 - frac)
        ent_coef = args.ent * max(0.2, 1.0 - frac)
        active = pool.choose_active(rng)
        active_name = pool.names[active] if active >= 0 else None  # pool.add may shift indices
        if active >= 0:
            inf.load_snapshot(pool.snapshots[active])

        t0 = time.perf_counter()
        policy.eval()
        for t in range(args.horizon):
            for h in halves:
                h.act(t, inf, args.async_step, active >= 0)
            for h in halves:
                h.collect(t, args.async_step)
        t1 = time.perf_counter()

        obs, act, logp, adv, ret = [], [], [], [], []
        for h in halves:
            a = h.advantages(h.bootstrap(inf), args.gamma, args.lam)
            m = h.mask.bool()
            obs.append(h.obs[m])
            act.append(h.acts[m])
            logp.append(h.logp[m])
            adv.append(a[m])
            ret.append((a + h.val)[m])
        obs, act, logp, adv, ret = (torch.cat(x) for x in (obs, act, logp, adv, ret))
        n = obs.shape[0]
        total_samples += n

        policy.train()
        mb = math.ceil(n / args.minibatches)
        stats = dict.fromkeys(("pg", "vf", "ent", "kl", "clip"), 0.0)
        updates = 0
        for _ in range(args.epochs):
            order = torch.randperm(n, device=device)
            for k in range(args.minibatches):
                idx = order[k * mb : (k + 1) * mb]
                with torch.autocast(device.type, dtype=torch.bfloat16, enabled=device.type == "cuda"):
                    logits, value = policy(obs[idx])
                new_logp, ent = evaluate(logits, act[idx])
                ratio = (new_logp - logp[idx]).exp()
                a = adv[idx]
                a = (a - a.mean()) / (a.std() + 1e-8)
                pg = -torch.min(ratio * a, ratio.clamp(1 - args.clip, 1 + args.clip) * a).mean()
                vf = 0.5 * (value - ret[idx]).pow(2).mean()
                loss = pg + args.vf * vf - ent_coef * ent.mean()
                opt.zero_grad(set_to_none=True)
                loss.backward()
                torch.nn.utils.clip_grad_norm_(policy.parameters(), args.max_grad)
                opt.step()
                with torch.no_grad():
                    stats["pg"] += pg.item()
                    stats["vf"] += vf.item()
                    stats["ent"] += ent.mean().item()
                    stats["kl"] += ((ratio - 1) - ratio.log()).mean().item()
                    stats["clip"] += ((ratio - 1).abs() > args.clip).float().mean().item()
                updates += 1
        if device.type == "cuda":
            torch.cuda.synchronize()
        t2 = time.perf_counter()
        it += 1
        if it % args.pool_every == 0:
            pool.add(policy, f"it{it}")

        rec = {
            "iter": it,
            "time": round(time.perf_counter() - start, 1),
            "samples": total_samples,
            "sps": round(n / (t2 - t0)),
            "rollout_s": round(t1 - t0, 3),
            "update_s": round(t2 - t1, 3),
            "lr": round(opt.param_groups[0]["lr"], 7),
            **{k: round(v / updates, 5) for k, v in stats.items()},
        }
        merged = {"rounds": 0, "self_len": [], "bot": [], "snapshot": []}
        for h in halves:
            for k, v in h.stats.items():
                merged[k] = merged[k] + v
            h.reset_stats()
        rec["rounds"] = merged["rounds"]
        if merged["self_len"]:
            rec["self_len"] = round(float(np.mean(merged["self_len"])), 1)
        for k in ("bot", "snapshot"):
            if merged[k]:
                rec[f"vs_{k}"] = [round(float(np.mean(merged[k])), 3), len(merged[k])]
        rec["pool"] = {"bot": round(pool.bot_rate, 3), **{nm: round(r, 3) for nm, r in zip(pool.names, pool.rate)}}
        if active_name is not None:
            rec["active"] = active_name

        if args.eval_every and it % args.eval_every == 0:
            from .evaluate import play_vs_bot

            ev = play_vs_bot(
                policy, device, args.mode, rounds=args.eval_rounds, envs=512, seed=10_000 + it, weapons=args.weapons
            )
            rec["eval_bot"] = {k: ev[k] for k in ("win", "draw", "loss", "rounds")}
            if best is None or ev["win"] > best:
                best = ev["win"]
                save(os.path.join(args.run, "best.pt"), policy, iteration=it, eval=ev)
        if it % args.save_every == 0:
            save(os.path.join(args.run, "latest.pt"), policy, iteration=it)
        log.write(json.dumps(rec) + "\n")
        log.flush()
        if it % args.print_every == 0 or "eval_bot" in rec:
            print(json.dumps(rec), flush=True)

    elapsed = time.perf_counter() - start
    save(os.path.join(args.run, "latest.pt"), policy, iteration=it)
    summary = {
        "iterations": it,
        "samples": total_samples,
        "seconds": round(elapsed, 1),
        "samples_per_s": round(total_samples / elapsed),
    }
    print(json.dumps(summary), flush=True)
    log.write(json.dumps({"summary": summary}) + "\n")
    log.close()
    return summary


def parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--run", default="runs/duel")
    p.add_argument("--mode", default="duel")
    p.add_argument("--symmetric", action="store_true", help="train on center-symmetric maps only")
    p.add_argument("--weapons", action="store_true", help="crates and weapons on (rulebook v2)")
    p.add_argument("--envs", type=int, default=8192)
    p.add_argument("--threads", type=int, default=0)
    p.add_argument("--async-step", action="store_true", help="two halves; CPU stepping overlaps GPU work")
    p.add_argument("--compile", action=argparse.BooleanOptionalAction, default=True)
    p.add_argument("--reward", default="winloss-v1")
    p.add_argument("--self-play", type=float, default=0.5, help="share of envs in pure self-play")
    p.add_argument("--bot-min", type=float, default=0.0, help="least share of pool rounds against the bot")
    p.add_argument("--pool-size", type=int, default=16)
    p.add_argument("--pool-every", type=int, default=25)
    p.add_argument("--horizon", type=int, default=64)
    p.add_argument("--epochs", type=int, default=2)
    p.add_argument("--minibatches", type=int, default=4)
    p.add_argument("--lr", type=float, default=5e-4)
    p.add_argument("--lr-floor", type=float, default=0.05, help="final learning rate as a share of --lr")
    p.add_argument("--gamma", type=float, default=0.997)
    p.add_argument("--lam", type=float, default=0.95)
    p.add_argument("--clip", type=float, default=0.2)
    p.add_argument("--vf", type=float, default=0.5)
    p.add_argument("--ent", type=float, default=0.01)
    p.add_argument("--max-grad", type=float, default=1.0)
    p.add_argument("--hidden", type=int, default=512)
    p.add_argument("--layers", type=int, default=3)
    p.add_argument("--minutes", type=float, default=0.0)
    p.add_argument("--iters", type=int, default=0)
    p.add_argument("--eval-every", type=int, default=50)
    p.add_argument("--eval-rounds", type=int, default=2048)
    p.add_argument("--save-every", type=int, default=25)
    p.add_argument("--print-every", type=int, default=10)
    p.add_argument("--seed", type=int, default=1)
    p.add_argument("--init", default="", help="checkpoint to start from")
    p.add_argument("--device", default="cuda" if torch.cuda.is_available() else "cpu")
    return p


if __name__ == "__main__":
    train(parser().parse_args())
