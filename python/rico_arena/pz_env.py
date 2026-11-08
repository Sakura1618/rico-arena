"""PettingZoo Parallel environment: every seat not given to a built-in bot is an agent."""

from __future__ import annotations

import numpy as np
from pettingzoo import ParallelEnv

from ._native import (
    ACTION_DIM,
    CONTROL_BOT,
    CONTROL_EXTERNAL,
    INFO_DIM,
    OBS_DIM,
    BatchEnv,
)
from .gym_env import action_space, observation_space
from .render import ascii_frame
from .vec import REWARDS, encode_actions


class ArenaParallelEnv(ParallelEnv):
    """One round per episode; all agents act every decision (30 Hz).

    Agents are named ``seat_<i>``. Destroyed tanks stay in ``agents`` until the round
    ends (their actions are ignored), so every agent terminates together.
    """

    metadata = {"name": "rico_arena_v1", "render_modes": ["ansi"], "is_parallelizable": True}

    def __init__(
        self,
        mode: str = "duel",
        symmetric: bool = False,
        players: int | None = None,
        bots=(),
        reward: str | dict = "winloss-v1",
        render_mode: str | None = None,
    ):
        self._env = BatchEnv(mode, 1, 0, symmetric, players, 1)
        self._env.set_auto_reset(False)
        self._env.set_reward(**(REWARDS[reward] if isinstance(reward, str) else reward))
        n = self._env.players
        self._bots = {int(b) for b in bots}
        self._seat = {f"seat_{i}": i for i in range(n) if i not in self._bots}
        self.possible_agents = list(self._seat)
        self.agents: list[str] = []
        self.render_mode = render_mode
        self._obs_space = observation_space()
        self._act_space = action_space()
        self._obs = np.zeros((n, OBS_DIM), np.float32)
        self._rew = np.zeros(n, np.float32)
        self._done = np.zeros(n, np.float32)
        self._info = np.zeros((1, INFO_DIM), np.int32)
        self._act = np.zeros((n, ACTION_DIM), np.int16)
        self._ctl = np.array(
            [CONTROL_BOT if i in self._bots else CONTROL_EXTERNAL for i in range(n)], np.uint8
        )
        self._rng = np.random.default_rng()

    def observation_space(self, agent):
        return self._obs_space

    def action_space(self, agent):
        return self._act_space

    def reset(self, seed: int | None = None, options: dict | None = None):
        if seed is not None:
            self._rng = np.random.default_rng(seed)
        self._env.reset_env(0, int(self._rng.integers(0, 2**63)))
        self._act[:] = 0
        self._env.observe(self._obs)
        self.agents = self.possible_agents[:]
        obs = {a: self._obs[self._seat[a]].copy() for a in self.agents}
        return obs, {a: {} for a in self.agents}

    def step(self, actions: dict):
        self._act[:] = 0
        for agent, action in actions.items():
            i = self._seat[agent]
            a = np.asarray(action, dtype=np.float32).reshape(4)
            encode_actions(a[:1], a[1:2], a[2:3] > 0, out=self._act[i : i + 1])
        self._env.step(self._act, self._ctl, self._obs, self._rew, self._done, self._info)
        over = bool(self._info[0, 0])
        agents = self.agents
        obs = {a: self._obs[self._seat[a]].copy() for a in agents}
        rewards = {a: float(self._rew[self._seat[a]]) for a in agents}
        terms = {a: over for a in agents}
        truncs = {a: False for a in agents}
        infos = {a: {} for a in agents}
        if over:
            for a in agents:
                infos[a] = {"outcome": int(self._info[0, 1]), "decisions": int(self._info[0, 2])}
            self.agents = []
        return obs, rewards, terms, truncs, infos

    def render(self):
        if self.render_mode == "ansi":
            return ascii_frame(self._env.snapshot(0))
        return None

    def state(self):
        return self._obs.copy()

    def close(self):
        pass
