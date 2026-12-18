#!/usr/bin/env bash
# Builds, lints and tests the workspace on Linux in Docker (Fedora, OpenSlide 4). The build
# output and Cargo's downloads live in Docker volumes, apart from the host's target folder.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
docker build -q -t eosin-linux "$root/scripts/linux" >/dev/null
docker run --rm \
  -v "$root":/src:ro \
  -v eosin-linux-target:/target -e CARGO_TARGET_DIR=/target \
  -v eosin-linux-cargo:/usr/local/cargo/registry \
  -v eosin-linux-git:/usr/local/cargo/git \
  eosin-linux \
  sh -c 'cargo clippy --workspace --all-targets --release -- -D warnings && cargo test --workspace --release'
