#!/usr/bin/env bash
# Builds Box2D v3 with plain gcc (no CMake) in a temp folder, then runs the comparison scene.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
work="$HOME/box2d-eval"
mkdir -p "$work/obj"
[ -d "$work/repo/.git" ] || git clone --depth 1 --quiet https://github.com/erincatto/box2d.git "$work/repo"
cd "$work/repo"
git log -1 --format='box2d commit %h %cs'
for f in src/*.c; do
  gcc -O3 -std=gnu17 -DNDEBUG -Iinclude -Isrc -c "$f" -o "$work/obj/$(basename "$f" .c).o" &
done
wait
gcc -O3 -std=gnu17 -DNDEBUG -Iinclude "$here/box2d_compare.c" "$work"/obj/*.o -lm -lpthread -o "$work/compare"
"$work/compare"
