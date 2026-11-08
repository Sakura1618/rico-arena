"""Runs one Python bot for the league: ``python -m rico_bot.host path/to/bot.py``.

Frames on standard input and output, the same layout as the JavaScript worker:
``u32 payload length | u32 kind | u32 sequence | payload``. Requests are START (1, a Start
message) and STATE (2, a State message); every request gets a RESULT (22):
``status u8 (0 ok, 2 fault) | 3 pad | microseconds u64 | action 8 bytes | error length
u32 | log length u32 | error | log``. The bot file is loaded at START, so its top-level code
counts toward the start.
"""

from __future__ import annotations

import importlib.util
import io
import random
import struct
import sys
import time
import traceback

from .protocol import Action, Start, State

START, STATE, RESULT = 1, 2, 22
LOG_LIMIT = 64 * 1024


class _Log(io.TextIOBase):
    """Collects what the bot prints, bounded."""

    def __init__(self) -> None:
        self.text = ""

    def write(self, s: str) -> int:
        if len(self.text) < LOG_LIMIT:
            self.text += s[: LOG_LIMIT - len(self.text)]
        return len(s)

    def take(self) -> str:
        t, self.text = self.text, ""
        return t


def _action(value) -> Action:
    if isinstance(value, Action):
        return value
    if value is None:
        return Action()
    if isinstance(value, dict):
        return Action(
            move=int(value.get("move", 0)),
            turn=int(value.get("turn", 0)),
            fire=int(bool(value.get("fire", False))),
            special=int(bool(value.get("special", False))),
        )
    move, turn, *rest = value
    fire = bool(rest[0]) if rest else False
    return Action(move=int(move), turn=int(turn), fire=int(fire))


def _result(status: int, used_us: int, action: Action | None, error: str, log: str) -> bytes:
    err = error.encode("utf-8", "replace")
    lg = log.encode("utf-8", "replace")
    body = bytearray(28)
    struct.pack_into("<BxxxQ", body, 0, status, max(0, used_us))
    if action is not None:
        clamp = lambda v: max(-32768, min(32767, v))  # noqa: E731
        struct.pack_into("<hhBB", body, 12, clamp(action.move), clamp(action.turn), action.fire & 1, action.special & 1)
    struct.pack_into("<II", body, 20, len(err), len(lg))
    return bytes(body) + err + lg


def main() -> None:
    path = sys.argv[1]
    out = sys.stdout.buffer
    inp = sys.stdin.buffer
    log = _Log()
    sys.stdout = log  # print() lands in the game log, never in the frame stream
    bot = None

    while True:
        head = inp.read(12)
        if len(head) < 12:
            return
        length, kind, seq = struct.unpack("<III", head)
        payload = inp.read(length)
        t0 = time.perf_counter_ns()
        status, action, error = 0, None, ""
        try:
            if kind == START:
                game = Start.read(payload)
                random.seed(game.seed)
                spec = importlib.util.spec_from_file_location("rico_bot_user", path)
                bot = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(bot)
                if not hasattr(bot, "decide"):
                    raise RuntimeError("the bot defines no decide(state) function")
                if hasattr(bot, "start"):
                    bot.start(game)
            elif kind == STATE:
                if bot is None:
                    raise RuntimeError("state before start")
                state = State.read(payload)
                state.tanks = state.tanks[: state.players]
                state.bullets = state.bullets[: state.bullet_count]
                action = _action(bot.decide(state))
            else:
                raise RuntimeError(f"unknown request {kind}")
        except Exception:  # the bot's fault: report it, the league records a crash
            status, action = 2, None
            error = "".join(traceback.format_exc(limit=8))[-2000:]
        used = (time.perf_counter_ns() - t0) // 1000
        body = _result(status, used, action, error, log.take())
        out.write(struct.pack("<III", len(body), RESULT, seq) + body)
        out.flush()


if __name__ == "__main__":
    main()
