"""The .policy export (crates/arena-policy reads it): header fields and weight layout."""

import os
import struct

import torch

from rico_arena import OBS_DIM, OBS_VERSION
from rico_arena.train.export import MAGIC, export
from rico_arena.train.policy import HEADS, MOVE_BINS, TURN_BINS, Policy, save


def test_saving_a_checkpoint_writes_the_policy_file(tmp_path):
    torch.manual_seed(3)
    p = Policy(hidden=32, layers=2)
    path = os.path.join(tmp_path, "best.pt")
    save(path, p, iteration=7)
    data = open(os.path.join(tmp_path, "best.policy"), "rb").read()
    assert data[:8] == MAGIC
    fmt, obs_version, obs_dim, hidden, layers = struct.unpack_from("<5I", data, 8)
    assert (fmt, obs_version, obs_dim, hidden, layers) == (1, OBS_VERSION, OBS_DIM, 32, 2)
    at = 28
    count, *heads = struct.unpack_from("<4I", data, at)
    assert count == 3 and tuple(heads) == HEADS
    at += 16
    for bins in (MOVE_BINS, TURN_BINS):
        (n,) = struct.unpack_from("<I", data, at)
        assert tuple(struct.unpack_from(f"<{n}h", data, at + 4)) == bins
        at += 4 + 2 * n
    (meta_len,) = struct.unpack_from("<I", data, at)
    at += 4 + meta_len
    weights = sum(t.numel() for name, t in p.state_dict().items() if not name.startswith("value"))
    assert len(data) - at == 4 * weights
    # the first trunk weight, row-major as PyTorch stores it
    first = struct.unpack_from("<f", data, at)[0]
    assert first == p.body[0].weight[0, 0].item()


def test_export_converts_an_existing_checkpoint(tmp_path):
    p = Policy(hidden=16, layers=1)
    pt = os.path.join(tmp_path, "old.pt")
    torch.save({"config": p.config, "state": p.state_dict(), "iteration": 1}, pt)
    out = export(pt)
    assert out.endswith("old.policy") and open(out, "rb").read(8) == MAGIC
