"""Text rendering of a native snapshot, for logs and the ``ansi`` render mode."""

from __future__ import annotations

from ._native import CELL

# Each cell is drawn 4 characters wide and 2 lines tall.
_W, _H = 4, 2


def ascii_frame(snap: dict) -> str:
    m = snap["map"]
    cols, rows = m["cols"], m["rows"]
    width, height = cols * _W + 1, rows * _H + 1
    grid = [[" "] * width for _ in range(height)]
    for r in range(rows + 1):
        for c in range(cols):
            if m["hwall"][r] >> c & 1:
                for k in range(_W + 1):
                    grid[r * _H][c * _W + k] = "-"
    for r in range(rows):
        for c in range(cols + 1):
            if m["vwall"][r] >> c & 1:
                for k in range(_H + 1):
                    ch = grid[r * _H + k][c * _W]
                    grid[r * _H + k][c * _W] = "|" if ch in " |" else "+"
    for r in range(rows):
        for c in range(cols):
            if not m["active"][r] >> c & 1:
                for k in range(1, _H):
                    for j in range(1, _W):
                        grid[r * _H + k][c * _W + j] = "#"
    for b in snap["bullets"]:
        x, y = b["x"] * _W // CELL, b["y"] * _H // CELL
        if 0 <= y < height and 0 <= x < width and grid[y][x] == " ":
            grid[y][x] = "."
    for i, t in enumerate(snap["tanks"]):
        x, y = t["x"] * _W // CELL, t["y"] * _H // CELL
        if 0 <= y < height and 0 <= x < width:
            grid[y][x] = str(i) if t["alive"] else "x"
    head = f"tick {snap['tick']} {snap['phase']} outcome {snap['outcome']}"
    return "\n".join([head] + ["".join(row) for row in grid])
