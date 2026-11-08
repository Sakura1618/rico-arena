"""Write a RicoArena bot in Python.

A bot is one file defining ``decide(state)`` and optionally ``start(game)``::

    from rico_bot import act

    def decide(state):
        return act(move=1024, turn=0, fire=state.tick % 30 == 0)

``game`` is a :class:`Start` and ``state`` a :class:`State`, with ``state.tanks`` trimmed
to the seats in play and ``state.bullets`` to the bullets in flight. ``decide`` returns an
:class:`Action`, a dict with ``move``, ``turn``, ``fire`` and ``special``, or a tuple
``(move, turn, fire)``; move and turn are integers in -1024..=1024, anything else forfeits.

The league runs the file with ``python -m rico_bot.host bot.py``: ``random`` is seeded from
the game, ``print`` goes to the game log, and a decision that takes longer than the wall
clock limit is skipped (the previous action holds). Python bots are trusted local code.
"""

from .protocol import (  # noqa: F401
    API_VERSION,
    Action,
    Bullet,
    Mode,
    Phase,
    Start,
    State,
    Tank,
    params,
)

LEVELS = 1024


def act(move: float = 0, turn: float = 0, fire: bool = False, special: bool = False) -> Action:
    """An action with move and turn rounded toward zero and clamped to ±1024."""
    clamp = lambda v: max(-LEVELS, min(LEVELS, int(v)))  # noqa: E731
    return Action(move=clamp(move), turn=clamp(turn), fire=int(bool(fire)), special=int(bool(special)))
