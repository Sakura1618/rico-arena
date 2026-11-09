"""Carries a policy trained on observation v1 over to a network for observation v2.

Observation v2 holds every v1 dimension, at new positions (``docs/ai/observation-v2.md``;
the Rust test ``v2_holds_v1_without_crates`` checks they match). The first layer's weights
for those inputs are copied to their new columns and the inputs v2 added (weapons, crates,
mines, more projectile slots) start at zero, so the new network plays exactly like the old
one until training teaches it the rest. The M6 strong baseline starts from the M3 policy
this way:

    python -m rico_arena.train.transplant ../models/duel-m3.pt ~/rico-runs/m3-v2.pt
"""

from __future__ import annotations

import argparse

import torch

from .. import obs_layout
from .policy import Policy, save

# Observation v1: (section, offset, slots, width), as in crates/arena-ai/src/obs_v1.rs.
V1_LAYOUT = [("self", 0, 1, 19), ("walls", 19, 1, 161), ("tanks", 180, 3, 17), ("bullets", 231, 20, 12)]
V1_DIM = 471


def v1_to_v2() -> list[int]:
    """For each v1 input, its position in v2."""
    v2 = {name: (off, slots, width) for name, off, slots, width in obs_layout()}
    to = []
    for name, off, slots, width in V1_LAYOUT:
        off2, slots2, width2 = v2[name]
        assert slots <= slots2 and width <= width2, name
        for s in range(slots):
            for d in range(width):
                to.append(off2 + s * width2 + d)
    assert len(to) == V1_DIM
    return to


def transplant(state: dict, config: dict) -> tuple[dict, dict]:
    assert config["obs_dim"] == V1_DIM, f"not an observation v1 policy: {config}"
    from .. import OBS_DIM

    new = Policy(obs_dim=OBS_DIM, hidden=config["hidden"], layers=config["layers"])
    out = {k: v.clone() for k, v in state.items()}
    w = state["body.0.weight"]
    w2 = torch.zeros(w.shape[0], OBS_DIM, dtype=w.dtype)
    w2[:, v1_to_v2()] = w
    out["body.0.weight"] = w2
    new.load_state_dict(out)
    return out, new.config


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("checkpoint", help="observation v1 checkpoint (.pt)")
    p.add_argument("out", help="observation v2 checkpoint to write (.pt, plus .policy)")
    args = p.parse_args()
    ck = torch.load(args.checkpoint, map_location="cpu", weights_only=False)
    state, config = transplant(ck["state"], ck["config"])
    policy = Policy(**config)
    policy.load_state_dict(state)
    save(args.out, policy, transplanted_from=args.checkpoint, source_versions=ck.get("versions"))
    print(f"{args.checkpoint} (obs {ck['config']['obs_dim']}) -> {args.out} (obs {config['obs_dim']})")


if __name__ == "__main__":
    main()
