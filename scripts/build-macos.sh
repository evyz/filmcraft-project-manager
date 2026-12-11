#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."
version="$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)"
app="dist/FilmCraft Packager.app"
binary="$app/Contents/MacOS/filmcraft-packager"
archive="dist/FilmCraft-Packager-v$version-macOS-universal.zip"

export MACOSX_DEPLOYMENT_TARGET=11.0
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --locked --release --target "$target"
done

mkdir -p "$app/Contents/MacOS"
lipo -create \
  target/aarch64-apple-darwin/release/filmcraft-packager \
  target/x86_64-apple-darwin/release/filmcraft-packager \
  -output "$binary"
lipo "$binary" -verify_arch arm64 x86_64

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>filmcraft-packager</string>
  <key>CFBundleIdentifier</key><string>com.filmcraft-packager.desktop</string>
  <key>CFBundleName</key><string>FilmCraft Packager</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
if [[ -f "$archive" ]]; then
  unlink "$archive"
fi
ditto -c -k --keepParent "$app" "$archive"
