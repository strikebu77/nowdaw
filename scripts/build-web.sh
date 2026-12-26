#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
profile=${PROFILE:-web}
tool=${WASM_BINDGEN:-target/web-tools/bin/wasm-bindgen}
if ! test -x "$tool"; then tool=wasm-bindgen; fi
cargo build --locked --lib -p nowdaw --target wasm32-unknown-unknown --profile "$profile"
if test "$profile" = dev; then profile=debug; fi
"$tool" --target web --out-dir web/pkg --no-typescript "target/wasm32-unknown-unknown/$profile/nowdaw.wasm"
