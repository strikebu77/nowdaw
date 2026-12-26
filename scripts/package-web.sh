#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
scripts/build-web.sh
mkdir -p dist/web
cp web/index.html web/output.js web/renderer.js web/offline.js web/icon.svg assets/Inter-OFL.txt assets/Phosphor-MIT.txt dist/web/
cp -R web/pkg dist/web/
echo 'Serve dist/web from localhost or HTTPS'
