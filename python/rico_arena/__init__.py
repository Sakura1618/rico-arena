"""RicoArena: a deterministic tank arena for reinforcement learning and scripted bots.

The native core (``rico_arena._native``) is the Rust kernel batched over many worlds.
``VecArena`` is the fast path used for training; ``rico_arena.gym_env`` and
``rico_arena.pz_env`` wrap single worlds in the Gymnasium and PettingZoo Parallel APIs.
"""

from ._native import (
    ACTION_DIM,
    API_VERSION,
    BOT_VERSION,
    CELL,
    CONTROL_BOT,
    CONTROL_EXTERNAL,
    CONTROL_IDLE,
    DECISION_TICKS,
    INFO_DIM,
    INPUT_LEVELS,
    KERNEL_VERSION,
    MAX_PLAYERS,
    OBS_DIM,
    OBS_VERSION,
    RULES_HASH,
    BatchEnv,
    obs_layout,
)
from .vec import MODES, REWARDS, VecArena, encode_actions

__version__ = "0.1.0"

__all__ = [
    "ACTION_DIM",
    "API_VERSION",
    "BOT_VERSION",
    "CELL",
    "CONTROL_BOT",
    "CONTROL_EXTERNAL",
    "CONTROL_IDLE",
    "DECISION_TICKS",
    "INFO_DIM",
    "INPUT_LEVELS",
    "KERNEL_VERSION",
    "MAX_PLAYERS",
    "MODES",
    "OBS_DIM",
    "OBS_VERSION",
    "REWARDS",
    "RULES_HASH",
    "BatchEnv",
    "VecArena",
    "encode_actions",
    "obs_layout",
]


def versions() -> dict:
    """Everything a protocol message or a season manifest has to carry."""
    return {
        "api": API_VERSION,
        "obs": OBS_VERSION,
        "bot": BOT_VERSION,
        "kernel": KERNEL_VERSION,
        "rules_hash": f"{RULES_HASH:016x}",
    }
