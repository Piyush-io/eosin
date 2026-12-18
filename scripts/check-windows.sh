#!/usr/bin/env bash
# Type-checks the Windows build (clippy, -D warnings) from macOS. Nothing is linked or run.
# Needs: rustup target x86_64-pc-windows-msvc, and Homebrew LLVM for clang-cl (blake3's C code).
set -euo pipefail
cd "$(dirname "$0")/.."

llvm="${LLVM_BIN:-$(brew --prefix llvm)/bin}"
target=x86_64-pc-windows-msvc
rustup target add "$target" >/dev/null

PKG_CONFIG_ALLOW_CROSS=1 \
CC_x86_64_pc_windows_msvc="$llvm/clang-cl" \
AR_x86_64_pc_windows_msvc="$llvm/llvm-lib" \
CARGO_TARGET_DIR=target/windows-check \
  cargo clippy --workspace --all-targets --release --target "$target" -- -D warnings
