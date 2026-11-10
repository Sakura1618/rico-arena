"""Policy network and the discrete action set used by the PPO trainer."""

from __future__ import annotations

import torch
import torch.nn as nn

from .._native import INPUT_LEVELS, OBS_DIM

#: Discrete choices mapped to the kernel's continuous inputs (R-TANK-006).
MOVE_BINS = (-INPUT_LEVELS, 0, INPUT_LEVELS)
TURN_BINS = (-1024, -512, -192, 0, 192, 512, 1024)
HEADS = (len(MOVE_BINS), len(TURN_BINS), 2)


class Policy(nn.Module):
    """Shared MLP trunk with three categorical heads (move, turn, fire) and a value head."""

    def __init__(self, obs_dim: int = OBS_DIM, hidden: int = 512, layers: int = 3):
        super().__init__()
        self.config = {"obs_dim": obs_dim, "hidden": hidden, "layers": layers}
        dims = [obs_dim] + [hidden] * layers
        body = []
        for a, b in zip(dims, dims[1:]):
            body += [nn.Linear(a, b), nn.ReLU()]
        self.body = nn.Sequential(*body)
        self.heads = nn.Linear(hidden, sum(HEADS))
        self.value = nn.Linear(hidden, 1)
        nn.init.orthogonal_(self.heads.weight, 0.01)
        nn.init.zeros_(self.heads.bias)
        nn.init.orthogonal_(self.value.weight, 1.0)
        nn.init.zeros_(self.value.bias)

    def forward(self, obs: torch.Tensor):
        h = self.body(obs)
        logits = self.heads(h).float()
        return torch.split(logits, HEADS, dim=-1), self.value(h).squeeze(-1).float()


def sample(logits: tuple[torch.Tensor, ...], greedy: bool = False):
    """Actions (int64 [n, 3]) and their summed log-probabilities."""
    actions, logp = [], 0.0
    for lg in logits:
        lsm = torch.log_softmax(lg, -1)
        if greedy:
            a = lg.argmax(-1)
        else:
            gumbel = -torch.log(-torch.log(torch.rand_like(lg).clamp_(1e-9, 1.0)))
            a = (lg + gumbel).argmax(-1)
        actions.append(a)
        logp = logp + lsm.gather(-1, a[:, None]).squeeze(-1)
    return torch.stack(actions, -1), logp


def evaluate(logits: tuple[torch.Tensor, ...], actions: torch.Tensor):
    """Log-probabilities and entropies of given actions."""
    logp, ent = 0.0, 0.0
    for k, lg in enumerate(logits):
        lsm = torch.log_softmax(lg, -1)
        logp = logp + lsm.gather(-1, actions[:, k : k + 1]).squeeze(-1)
        ent = ent - (lsm.exp() * lsm).sum(-1)
    return logp, ent


class ActionCodec:
    """Turns sampled bin indices into the kernel's int16 (move, turn, fire) triples."""

    def __init__(self, device):
        self.move = torch.tensor(MOVE_BINS, dtype=torch.int16, device=device)
        self.turn = torch.tensor(TURN_BINS, dtype=torch.int16, device=device)

    def __call__(self, a: torch.Tensor) -> torch.Tensor:
        return torch.stack((self.move[a[:, 0]], self.turn[a[:, 1]], a[:, 2].to(torch.int16)), 1)


def save(path, policy: Policy, **extra):
    """Saves a checkpoint, and next to it the same weights as a ``.policy`` file for the
    league and the browser (``export.py``)."""
    import os

    from .. import versions
    from .export import meta_of, write_policy

    checkpoint = {"config": policy.config, "state": policy.state_dict(), "versions": versions(), **extra}
    torch.save(checkpoint, path)
    write_policy(os.path.splitext(path)[0] + ".policy", policy.config, checkpoint["state"], meta_of(checkpoint, path))


def load(path, device="cpu") -> Policy:
    # weights_only: tensors and plain data only, so a checkpoint from elsewhere cannot run
    # code while it loads (M7 security review); every checkpoint this project writes loads so
    ck = torch.load(path, map_location=device, weights_only=True)
    p = Policy(**ck["config"]).to(device)
    p.load_state_dict(ck["state"])
    p.eval()
    return p
