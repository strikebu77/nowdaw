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
    scripts/build-web.sh
    scripts/check-web.sh
fi
