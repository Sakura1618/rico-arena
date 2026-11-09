"""Vectorized environment over the native batch, with reusable buffers and async steps."""

from __future__ import annotations

import threading
import weakref

import numpy as np

from ._native import (
    ACTION_DIM,
    CONTROL_BOT,
    CONTROL_EXTERNAL,
    INFO_DIM,
    INPUT_LEVELS,
    OBS_DIM,
    BatchEnv,
)

MODES = ("duel", "ffa", "teams", "deathmatch")

#: Named, versioned reward presets. ``winloss-v1`` is the default: only the round result
#: counts. ``winloss-draw-v1`` also charges half a loss for a draw (in 1v1 draws are
#: almost all trades: both tanks hit within a moment). ``shaped-v1`` adds small terms for
#: tanks destroyed, for multi-player modes.
REWARDS = {
    "winloss-v1": dict(win=1.0, loss=-1.0, draw=0.0, enemy_down=0.0, ally_down=0.0, self_down=0.0),
    "winloss-draw-v1": dict(win=1.0, loss=-1.0, draw=-0.5, enemy_down=0.0, ally_down=0.0, self_down=0.0),
    "shaped-v1": dict(win=1.0, loss=-1.0, draw=0.0, enemy_down=0.2, ally_down=-0.2, self_down=-0.2),
}


def encode_actions(move, turn, fire, out=None):
    """Plain actions (move, turn in [-1, 1], fire bool) to the kernel's int16 triples."""
    move = np.clip(np.asarray(move, dtype=np.float64), -1.0, 1.0)
    turn = np.clip(np.asarray(turn, dtype=np.float64), -1.0, 1.0)
    if out is None:
        out = np.empty((move.size, ACTION_DIM), dtype=np.int16)
    out[:, 0] = np.rint(move * INPUT_LEVELS)
    out[:, 1] = np.rint(turn * INPUT_LEVELS)
    out[:, 2] = np.asarray(fire, dtype=bool)
    return out


class VecArena:
    """``num_envs`` worlds of one mode; every seat is an agent, slot-major.

    Arrays (all C-contiguous, reused across steps): ``obs`` float32 [agents, OBS_DIM],
    ``rewards`` and ``dones`` float32 [agents], ``info`` int32 [envs, 4] (finished, outcome
    code, decisions in the round, round index), ``actions`` int16 [agents, 3] and
    ``control`` uint8 [agents]. Pass ``buffers`` to use your own arrays, e.g. NumPy views of
    pinned PyTorch tensors, so results land where the GPU copy starts.

    A finished round restarts at once: the observation written for a done env already
    belongs to its next round.
    """

    def __init__(
        self,
        mode: str = "duel",
        num_envs: int = 1024,
        seed: int = 0,
        symmetric: bool = False,
        players: int | None = None,
        threads: int = 0,
        reward: str | dict = "winloss-v1",
        buffers: dict | None = None,
        weapons: bool = False,
    ):
        self.env = BatchEnv(mode, num_envs, seed, symmetric, players, threads, weapons)
        self.mode = mode
        self.num_envs = num_envs
        self.players = self.env.players
        self.agents = self.env.agents
        #: Side of each seat. Outcome codes in ``info`` name a side: the seat itself, or the
        #: team (0 or 1) in teams mode.
        self.sides = np.asarray(self.env.sides, dtype=np.int64)
        self.set_reward(reward)
        b = buffers or {}
        self.obs = b.get("obs", np.zeros((self.agents, OBS_DIM), np.float32))
        self.rewards = b.get("rewards", np.zeros(self.agents, np.float32))
        self.dones = b.get("dones", np.zeros(self.agents, np.float32))
        self.info = b.get("info", np.zeros((num_envs, INFO_DIM), np.int32))
        self.actions = b.get("actions", np.zeros((self.agents, ACTION_DIM), np.int16))
        self.control = b.get("control", np.full(self.agents, CONTROL_EXTERNAL, np.uint8))
        self._worker: threading.Thread | None = None
        self._go, self._done, self._stop = threading.Event(), threading.Event(), threading.Event()
        self._busy = False
        self._closed = False
        self._error: BaseException | None = None

    def set_reward(self, reward: str | dict) -> None:
        weights = REWARDS[reward] if isinstance(reward, str) else dict(reward)
        self.reward = weights
        self.env.set_reward(**weights)

    def use_bots(self, seats) -> None:
        """Hand the given agent indices to the built-in bot; the rest stay external."""
        self.control[:] = CONTROL_EXTERNAL
        self.control[np.asarray(seats, dtype=np.int64)] = CONTROL_BOT

    def reset(self) -> np.ndarray:
        self.env.observe(self.obs)
        return self.obs

    def step(self, actions: np.ndarray | None = None):
        if actions is not None:
            self.actions[...] = actions
        self.env.step(self.actions, self.control, self.obs, self.rewards, self.dones, self.info)
        return self.obs, self.rewards, self.dones, self.info

    # Double buffering: start a step on a persistent worker thread (the native step
    # releases the GIL), do other work, then wait. Do not touch the arrays in between.
    def step_async(self, actions: np.ndarray | None = None) -> None:
        if self._closed:
            raise RuntimeError("VecArena is closed")
        if self._busy:
            raise RuntimeError("step_async called twice without step_wait")
        if actions is not None:
            self.actions[...] = actions
        if self._worker is None:
            # The thread holds only a weak reference, so dropping the VecArena frees it
            # and __del__ stops the thread.
            self._worker = threading.Thread(
                target=VecArena._work,
                args=(weakref.ref(self), self._go, self._done, self._stop),
                daemon=True,
            )
            self._worker.start()
        self._busy = True
        self._done.clear()
        self._go.set()

    def step_wait(self):
        if not self._busy:
            raise RuntimeError("step_wait called without step_async")
        self._done.wait()
        self._busy = False
        if self._error is not None:
            e, self._error = self._error, None
            raise e
        return self.obs, self.rewards, self.dones, self.info

    @staticmethod
    def _work(ref, go: threading.Event, done: threading.Event, stop: threading.Event) -> None:
        while True:
            go.wait()
            go.clear()
            if stop.is_set():
                return
            self = ref()
            if self is None:
                return
            try:
                self.env.step(
                    self.actions, self.control, self.obs, self.rewards, self.dones, self.info
                )
            except BaseException as e:  # re-raised in step_wait
                self._error = e
            del self
            done.set()

    def close(self) -> None:
        """Waits for a pending async step, then stops the worker thread."""
        if self._closed:
            return
        if self._busy:
            self._done.wait()
            self._busy = False
        self._closed = True
        self._stop.set()
        self._go.set()
        if self._worker is not None:
            self._worker.join()
            self._worker = None

    def __del__(self):
        # Signal only: joining from a finalizer can hang at interpreter exit.
        stop, go = getattr(self, "_stop", None), getattr(self, "_go", None)
        if stop is not None and go is not None:
            stop.set()
            go.set()

    def hashes(self) -> list[int]:
        return self.env.hashes()

    def stats(self) -> dict:
        return self.env.stats()
