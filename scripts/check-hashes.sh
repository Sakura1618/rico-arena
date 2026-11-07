#!/usr/bin/env bash
# R-INV-005: the kernel built natively and for WASM must reproduce the golden scenario
# hashes bit for bit. CI runs this on Linux and Windows.
set -euo pipefail

cd "$(dirname "$0")/.."
golden=crates/arena-check/golden-hashes.txt
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT

cargo build --release -q -p arena-check
cargo build --release -q -p arena-wasm --target wasm32-unknown-unknown

./target/release/arena-check hashes > "$out/native.txt"
node scripts/wasm-hashes.mjs target/wasm32-unknown-unknown/release/arena_wasm.wasm > "$out/wasm.txt"

diff "$golden" "$out/native.txt"
diff "$golden" "$out/wasm.txt"
echo "hashes match: native and wasm on $(uname -s)"
