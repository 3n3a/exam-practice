#!/usr/bin/env bash
# Static Linux binaries (no glibc). Needs zig, cargo-zigbuild and the musl rustup targets.
set -euo pipefail
cd "$(dirname "$0")/.."
for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do
  cargo zigbuild --release --locked --target "$target"
  file "target/$target/release/exam-practice"
done
