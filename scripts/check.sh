#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
scripts/check-plugins.sh
if rustup target list --installed | grep -qx wasm32-unknown-unknown; then
    cargo clippy --locked --target wasm32-unknown-unknown --lib -- -D warnings
fi
if test "${1:-}" = --web; then
    node scripts/check-worklet.cjs
    scripts/build-web.sh
    node scripts/check-web.cjs
    node scripts/check-web.cjs --takes
    node scripts/check-web.cjs --levels
    node scripts/check-web.cjs --sidechain
    node scripts/check-web.cjs --controllers
    node scripts/check-web.cjs --recovery
    node scripts/check-web.cjs --monitor
    node scripts/check-web.cjs --search
    node scripts/check-web.cjs --meter
    node scripts/check-web.cjs --section
    node scripts/check-web.cjs --sampler
    node scripts/check-web.cjs --midi-in
    node scripts/check-web.cjs --portable
fi
