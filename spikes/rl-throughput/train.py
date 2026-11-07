"""Throwaway end-to-end PPO throughput check.

Measures agent-steps per second across the whole loop: kernel step, host-to-GPU
transfer, policy forward, and PPO update. It is not tuned for learning quality.
Self-play: one shared policy drives both tanks.

Usage: python train.py [--envs 8192] [--horizon 32] [--iters 30] [--hidden 256]
"""
import argparse
import time

import numpy as np
import torch
import torch.nn as nn

import rl_spike

MOVE_BINS = torch.tensor([-1024, 0, 1024], dtype=torch.int32)
TURN_BINS = torch.tensor([-1024, -384, 0, 384, 1024], dtype=torch.int32)


class Policy(nn.Module):
    def __init__(self, obs_size, hidden):
        super().__init__()
        self.body = nn.Sequential(
            nn.Linear(obs_size, hidden), nn.ReLU(),
            nn.Linear(hidden, hidden), nn.ReLU(),
        )
        self.move = nn.Linear(hidden, 3)
        self.turn = nn.Linear(hidden, 5)
        self.fire = nn.Linear(hidden, 2)
        self.value = nn.Linear(hidden, 1)

    def forward(self, x):
        h = self.body(x)
        return self.move(h), self.turn(h), self.fire(h), self.value(h).squeeze(-1)


def sample(logits):
    gumbel = -torch.log(-torch.log(torch.rand_like(logits).clamp_min(1e-9)))
    action = (logits + gumbel).argmax(-1)
    logp = torch.log_softmax(logits, -1).gather(-1, action[:, None]).squeeze(-1)
    return action, logp


def log_prob(logits, action):
    logp_all = torch.log_softmax(logits, -1)
    logp = logp_all.gather(-1, action[:, None]).squeeze(-1)
    entropy = -(logp_all.exp() * logp_all).sum(-1)
    return logp, entropy


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--envs", type=int, default=8192)
    parser.add_argument("--horizon", type=int, default=32)
    parser.add_argument("--iters", type=int, default=30)
    parser.add_argument("--hidden", type=int, default=256)
    parser.add_argument("--epochs", type=int, default=1)
    parser.add_argument("--minibatches", type=int, default=4)
    args = parser.parse_args()

    device = torch.device("cuda")
    torch.backends.cuda.matmul.allow_tf32 = True
    env = rl_spike.VecEnv(args.envs, 1)
    agents = args.envs * 2
    obs_size = env.obs_size

    # Pinned host buffers shared with Rust through NumPy, so nothing is copied on the host.
    obs_t = torch.zeros(agents, obs_size, dtype=torch.float32).pin_memory()
    rew_t = torch.zeros(agents, dtype=torch.float32).pin_memory()
    done_t = torch.zeros(agents, dtype=torch.float32).pin_memory()
    act_t = torch.zeros(agents, 3, dtype=torch.int32).pin_memory()
    obs_np, rew_np, done_np, act_np = obs_t.numpy(), rew_t.numpy(), done_t.numpy(), act_t.numpy()

    policy = Policy(obs_size, args.hidden).to(device)
    optimizer = torch.optim.Adam(policy.parameters(), lr=3e-4, fused=True)
    move_bins, turn_bins = MOVE_BINS.to(device), TURN_BINS.to(device)

    T = args.horizon
    obs_buf = torch.zeros(T, agents, obs_size, device=device, dtype=torch.bfloat16)
    act_buf = torch.zeros(T, agents, 3, device=device, dtype=torch.int64)
    logp_buf = torch.zeros(T, agents, device=device)
    val_buf = torch.zeros(T, agents, device=device)
    rew_buf = torch.zeros(T, agents, device=device)
    done_buf = torch.zeros(T, agents, device=device)

    env.step(act_np, obs_np, rew_np, done_np)
    timings = {"env": 0.0, "h2d": 0.0, "policy": 0.0, "update": 0.0}
    steps = 0
    wall_start = None

    for it in range(args.iters):
        if it == 3:  # Warm-up iterations are excluded from the measurement.
            torch.cuda.synchronize()
            wall_start = time.perf_counter()
            steps = 0
            timings = dict.fromkeys(timings, 0.0)
        for t in range(T):
            t0 = time.perf_counter()
            obs = obs_t.to(device, non_blocking=True)
            rew = rew_t.to(device, non_blocking=True)
            done = done_t.to(device, non_blocking=True)
            torch.cuda.synchronize()
            t1 = time.perf_counter()
            with torch.no_grad(), torch.autocast("cuda", dtype=torch.bfloat16):
                lm, lt, lf, value = policy(obs)
            am, pm = sample(lm.float())
            at, pt = sample(lt.float())
            af, pf = sample(lf.float())
            obs_buf[t] = obs.to(torch.bfloat16)
            act_buf[t, :, 0], act_buf[t, :, 1], act_buf[t, :, 2] = am, at, af
            logp_buf[t] = pm + pt + pf
            val_buf[t] = value.float()
            rew_buf[t], done_buf[t] = rew, done
            action = torch.stack((move_bins[am], turn_bins[at], af.to(torch.int32)), 1)
            act_t.copy_(action, non_blocking=True)
            torch.cuda.synchronize()
            t2 = time.perf_counter()
            env.step(act_np, obs_np, rew_np, done_np)
            t3 = time.perf_counter()
            timings["h2d"] += t1 - t0
            timings["policy"] += t2 - t1
            timings["env"] += t3 - t2
            steps += agents

        t4 = time.perf_counter()
        with torch.no_grad():
            adv = torch.zeros_like(rew_buf)
            last = torch.zeros(agents, device=device)
            for t in reversed(range(T - 1)):
                nonterminal = 1.0 - done_buf[t + 1]
                delta = rew_buf[t + 1] + 0.995 * val_buf[t + 1] * nonterminal - val_buf[t]
                last = delta + 0.995 * 0.95 * nonterminal * last
                adv[t] = last
            ret = adv + val_buf
        flat_obs = obs_buf.view(-1, obs_size)
        flat_act = act_buf.view(-1, 3)
        flat_logp, flat_adv, flat_ret = logp_buf.view(-1), adv.view(-1), ret.view(-1)
        batch = flat_obs.shape[0]
        for _ in range(args.epochs):
            order = torch.randperm(batch, device=device)
            for chunk in order.chunk(args.minibatches):
                with torch.autocast("cuda", dtype=torch.bfloat16):
                    lm, lt, lf, value = policy(flat_obs[chunk].float())
                pm, em = log_prob(lm.float(), flat_act[chunk, 0])
                pt, et = log_prob(lt.float(), flat_act[chunk, 1])
                pf, ef = log_prob(lf.float(), flat_act[chunk, 2])
                ratio = (pm + pt + pf - flat_logp[chunk]).exp()
                a = flat_adv[chunk]
                a = (a - a.mean()) / (a.std() + 1e-8)
                loss = -torch.min(ratio * a, ratio.clamp(0.8, 1.2) * a).mean()
                loss = loss + 0.5 * (value.float() - flat_ret[chunk]).pow(2).mean()
                loss = loss - 0.01 * (em + et + ef).mean()
                optimizer.zero_grad(set_to_none=True)
                loss.backward()
                optimizer.step()
        torch.cuda.synchronize()
        timings["update"] += time.perf_counter() - t4

    elapsed = time.perf_counter() - wall_start
    print(f"envs={args.envs} agents={agents} horizon={T} hidden={args.hidden} obs={obs_size}")
    print(f"end-to-end agent-steps/s: {steps / elapsed:,.0f}")
    for name, seconds in timings.items():
        print(f"  {name:7s} {seconds:7.2f} s  {100 * seconds / elapsed:5.1f}%")
    print(f"  game time simulated per wall second: {steps / elapsed / 2 / 30 / 3600:.1f} hours")


if __name__ == "__main__":
    main()
