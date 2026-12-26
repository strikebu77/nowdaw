#!/bin/sh
# Exercise the binary loading boundary using only the CLAP examples and the VST3 bindings’ gain example.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --examples -p nowdaw
for plugin in gain voice; do
    case "$(uname -s)" in
        Darwin) file=lib$plugin.dylib ;;
        MINGW*|MSYS*|CYGWIN*) file=$plugin.dll ;;
        *) file=lib$plugin.so ;;
    esac
    cp "target/debug/examples/$file" "target/$plugin.clap"
done
python3 scripts/build-vst3-fixture.py
cargo test --locked -p nowdaw --lib plugins:: -- --include-ignored
