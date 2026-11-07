#!/usr/bin/env bash
# Builds the kernel spike natively and for WASM, then compares both runs with the golden hashes.
set -euo pipefail

cd "$(dirname "$0")/../spikes/kernel-fixed-point"
out="$(pwd)/target-check"
rm -rf "$out"
mkdir -p "$out"
trap 'rm -rf "$out"' EXIT

flags=(--edition 2021 -C opt-level=3 -C codegen-units=1 -C lto=fat -C panic=abort)
rustc "${flags[@]}" hash_only.rs -o "$out/hash_only.exe"
rustc "${flags[@]}" --target wasm32-unknown-unknown --crate-type cdylib wasm_entry.rs -o "$out/spike.wasm"

"$out/hash_only.exe" > "$out/native.txt"
node run_wasm.mjs "$out/spike.wasm" | sed -E 's/ +\(.*$//' > "$out/wasm.txt"

diff golden-hashes.txt "$out/native.txt"
diff golden-hashes.txt "$out/wasm.txt"
echo "hashes match: native and wasm on $(uname -s)"
