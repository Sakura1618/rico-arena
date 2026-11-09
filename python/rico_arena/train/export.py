"""Writes a trainer checkpoint as a ``.policy`` file: the weight format the league and the
browser load without PyTorch (``crates/arena-policy``, decision 0007).

    python -m rico_arena.train.export models/duel-m3.pt            # -> models/duel-m3.policy
    python -m rico_arena.train.export runs/duel/best.pt --out x.policy

``ppo.save`` writes the ``.policy`` next to every checkpoint it saves.
"""

from __future__ import annotations

import argparse
import json
import os
import struct

import numpy as np
import torch

from .. import OBS_VERSION
from .policy import HEADS, MOVE_BINS, TURN_BINS

MAGIC = b"RICOPOL1"
FORMAT = 1


def policy_bytes(config: dict, state: dict, meta: dict) -> bytes:
    """The ``.policy`` bytes of a ``Policy`` with ``config`` and ``state_dict`` ``state``."""
    layers, hidden = config["layers"], config["hidden"]
    out = bytearray(MAGIC)
    out += struct.pack("<5I", FORMAT, OBS_VERSION, config["obs_dim"], hidden, layers)
    out += struct.pack("<4I", 3, *HEADS)
    for bins in (MOVE_BINS, TURN_BINS):
        out += struct.pack(f"<I{len(bins)}h", len(bins), *bins)
    text = json.dumps(meta, separators=(",", ":"), sort_keys=True).encode("utf-8")
    out += struct.pack("<I", len(text)) + text

    def tensor(name: str) -> bytes:
        return np.ascontiguousarray(state[name].detach().float().cpu().numpy(), dtype="<f4").tobytes()

    # body is Sequential(Linear, ReLU, Linear, ReLU, ...): the Linear layers are 0, 2, 4, ...
    for k in range(layers):
        out += tensor(f"body.{2 * k}.weight") + tensor(f"body.{2 * k}.bias")
    out += tensor("heads.weight") + tensor("heads.bias")
    return bytes(out)


def meta_of(checkpoint: dict, path: str) -> dict:
    """What the browser and the league show about a checkpoint."""
    meta = {"source": os.path.basename(path), "versions": checkpoint.get("versions", {})}
    for key in ("iteration", "eval"):
        if key in checkpoint:
            meta[key] = checkpoint[key]
    return meta


def write_policy(path: str, config: dict, state: dict, meta: dict) -> None:
    tmp = path + ".tmp"
    with open(tmp, "wb") as f:
        f.write(policy_bytes(config, state, meta))
    os.replace(tmp, path)


def export(checkpoint_path: str, out: str | None = None) -> str:
    ck = torch.load(checkpoint_path, map_location="cpu", weights_only=False)
    out = out or os.path.splitext(checkpoint_path)[0] + ".policy"
    write_policy(out, ck["config"], ck["state"], meta_of(ck, checkpoint_path))
    return out


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("checkpoint")
    p.add_argument("--out")
    a = p.parse_args()
    print(export(a.checkpoint, a.out))


if __name__ == "__main__":
    main()
