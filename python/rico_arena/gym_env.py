"""Gymnasium single-agent environment: one seat for the learner, built-in bots elsewhere."""

from __future__ import annotations

import gymnasium as gym
import numpy as np
from gymnasium import spaces

from ._native import (
    ACTION_DIM,
    CONTROL_BOT,
    CONTROL_EXTERNAL,
    INFO_DIM,
    OBS_DIM,
    BatchEnv,
)
from .render import ascii_frame
from .vec import REWARDS, encode_actions

#: Observation values stay inside this range (see docs/ai/observation-v1.md).
OBS_BOUND = 4.0


def observation_space() -> spaces.Box:
    return spaces.Box(-OBS_BOUND, OBS_BOUND, (OBS_DIM,), np.float32)


def action_space() -> spaces.Box:
    """move, turn in [-1, 1]; fire and special count as pressed when positive."""
    return spaces.Box(-1.0, 1.0, (4,), np.float32)


class ArenaEnv(gym.Env):
    """One round per episode. ``seat`` None draws the learner's seat at every reset."""

    metadata = {"render_modes": ["ansi"], "render_fps": 30}

    def __init__(
        self,
        mode: str = "duel",
        seat: int | None = None,
        symmetric: bool = False,
        players: int | None = None,
        reward: str | dict = "winloss-v1",
        render_mode: str | None = None,
    ):
        self._env = BatchEnv(mode, 1, 0, symmetric, players, 1)
        self._env.set_auto_reset(False)
        self._env.set_reward(**(REWARDS[reward] if isinstance(reward, str) else reward))
        self.players = self._env.players
        if seat is not None and not 0 <= seat < self.players:
            raise ValueError(f"seat {seat} out of range for {self.players} players")
        self._fixed_seat = seat
        self.seat = 0 if seat is None else seat
        self.render_mode = render_mode
        self.observation_space = observation_space()
        self.action_space = action_space()
        n = self.players
        self._obs = np.zeros((n, OBS_DIM), np.float32)
        self._rew = np.zeros(n, np.float32)
        self._done = np.zeros(n, np.float32)
        self._info = np.zeros((1, INFO_DIM), np.int32)
        self._act = np.zeros((n, ACTION_DIM), np.int16)
        self._ctl = np.full(n, CONTROL_BOT, np.uint8)

    def reset(self, *, seed: int | None = None, options: dict | None = None):
        super().reset(seed=seed)
        self.seat = self._fixed_seat
        if options and "seat" in options:
            self.seat = int(options["seat"])
            if not 0 <= self.seat < self.players:
                raise ValueError(f"seat {self.seat} out of range for {self.players} players")
        if self.seat is None:
            self.seat = int(self.np_random.integers(self.players))
        self._ctl[:] = CONTROL_BOT
        self._ctl[self.seat] = CONTROL_EXTERNAL
        self._act[:] = 0
        self._env.reset_env(0, int(self.np_random.integers(0, 2**63)))
        self._env.observe(self._obs)
        return self._obs[self.seat].copy(), {"seat": self.seat}

    def step(self, action):
        a = np.asarray(action, dtype=np.float32).reshape(4)
        encode_actions(a[:1], a[1:2], a[2:3] > 0, out=self._act[self.seat : self.seat + 1])
        self._env.step(self._act, self._ctl, self._obs, self._rew, self._done, self._info)
        terminated = bool(self._done[self.seat] > 0)
        info = {"seat": self.seat}
        if terminated:
            info["outcome"] = int(self._info[0, 1])
            info["decisions"] = int(self._info[0, 2])
        return self._obs[self.seat].copy(), float(self._rew[self.seat]), terminated, False, info

    def render(self):
        if self.render_mode == "ansi":
            return ascii_frame(self._env.snapshot(0))
        return None

    def snapshot(self) -> dict:
        return self._env.snapshot(0)
