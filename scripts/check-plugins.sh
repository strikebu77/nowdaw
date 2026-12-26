#!/bin/sh
# Exercise the binary loading boundary using only the CLAP examples and the VST3 bindings’ gain example.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --examples -p nowdaw
case "$(uname -s)" in
    Darwin) prefix=lib; ext=dylib; python=python3 ;;
    MINGW*|MSYS*|CYGWIN*) prefix=''; ext=dll; python=python ;;
    *) prefix=lib; ext=so; python=python3 ;;
esac
for plugin in gain voice; do
    cp "target/debug/examples/$prefix$plugin.$ext" "target/$plugin.clap"
done
"$python" scripts/build-vst3-fixture.py
cargo test --locked -p nowdaw --lib plugins:: -- --include-ignored
