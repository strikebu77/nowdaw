#!/bin/sh
# Make a local, ad-hoc signed application using the active native toolchain.
set -eu
cd "$(dirname "$0")/.."
if test "$(uname -s)" != Darwin; then echo 'Build the Mac application on macOS' >&2; exit 1; fi
cargo build --locked --release -p nowdaw --bin nowdaw
version=$(target/release/nowdaw --version | cut -d ' ' -f 2)
app="dist/NowDAW.app"
resources="$app/Contents/Resources"
mkdir -p "$resources" "$app/Contents/MacOS" target/NowDAW.iconset
cp target/release/nowdaw "$app/Contents/MacOS/nowdaw"
cp assets/Inter-OFL.txt assets/Phosphor-MIT.txt "$resources"
if test "${REBUILD_ICON:-0}" = 1; then
    for px in 16 32 128 256 512; do
        name="target/NowDAW.iconset/icon_${px}x${px}"
        rsvg-convert -w "$px" -h "$px" web/icon.svg -o "$name.png"
        rsvg-convert -w "$((px*2))" -h "$((px*2))" web/icon.svg -o "$name@2x.png"
    done
    iconutil -c icns target/NowDAW.iconset -o assets/NowDAW.icns
fi
cp assets/NowDAW.icns "$resources"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>NowDAW</string>
  <key>CFBundleDisplayName</key><string>NowDAW</string>
  <key>CFBundleExecutable</key><string>nowdaw</string>
  <key>CFBundleIconFile</key><string>NowDAW.icns</string>
  <key>CFBundleIdentifier</key><string>studio.nowdaw.NowDAW</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>NowDAW uses the selected audio input when you record an audio track or enable input monitoring.</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
</dict></plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
echo "Local application ready in $app"
