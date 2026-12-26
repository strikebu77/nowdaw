#!/bin/sh
# Run after the workspace tests and a web build. The portable check uses the desktop binary.
set -eu
cd "$(dirname "$0")/.."
node scripts/check-worklet.cjs
node scripts/check-web.cjs
for scenario in takes levels sidechain controllers recovery monitor search meter section sampler midi-in portable; do
    echo "Checking browser scenario: $scenario"
    node scripts/check-web.cjs "--$scenario"
done
