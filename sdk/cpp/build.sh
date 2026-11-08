#!/bin/sh
# Builds a C++ bot to WebAssembly with clang (no standard library):
#   sh sdk/cpp/build.sh sdk/cpp/bots/basic.cpp out/basic.wasm
set -e
src=${1:-sdk/cpp/bots/basic.cpp}
out=${2:-sdk/cpp/build/basic.wasm}
mkdir -p "$(dirname "$out")"
${CXX:-clang++} --target=wasm32 -std=c++17 -O2 -nostdlib -fno-exceptions -fno-rtti \
  -mbulk-memory -Wall -Wextra -Werror \
  -Wl,--no-entry -Wl,-z,stack-size=65536 -Wl,--strip-all \
  -I "$(dirname "$0")" "$src" -o "$out"
echo "built $out ($(wc -c < "$out") bytes)"
