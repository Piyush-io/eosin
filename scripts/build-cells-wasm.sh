#!/usr/bin/env bash
# Builds the cell counter for the browser: dist/eosin-cells.wasm (crates/cells-wasm).
# No SIMD: Safari 15 runs it too.
set -euo pipefail
cd "$(dirname "$0")/.."

target=wasm32-unknown-unknown
rustup target add "$target" >/dev/null
CARGO_PROFILE_RELEASE_LTO=true CARGO_PROFILE_RELEASE_PANIC=abort CARGO_PROFILE_RELEASE_STRIP=true CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
  cargo build --release --target "$target" --target-dir target/wasm -p wsi-cells-wasm
mkdir -p dist
cp "target/wasm/$target/release/wsi_cells_wasm.wasm" dist/eosin-cells.wasm
ls -l dist/eosin-cells.wasm
