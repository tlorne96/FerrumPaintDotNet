#!/usr/bin/env bash
# Builds a universal (arm64 + x86_64) Ferrum Paint.app and a .dmg. Run on macOS from the repo root.
set -euo pipefail
VERSION=$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/')
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo build --locked --release --target aarch64-apple-darwin
cargo build --locked --release --target x86_64-apple-darwin
rm -rf dist/macos && mkdir -p dist/macos
APP="dist/macos/Ferrum Paint.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/ferrum-paint" \
  target/aarch64-apple-darwin/release/ferrum-paint target/x86_64-apple-darwin/release/ferrum-paint
chmod +x "$APP/Contents/MacOS/ferrum-paint"

# icon: the app can draw its own icon at any size
ICONSET=dist/macos/FerrumPaint.iconset
mkdir -p "$ICONSET"
BIN="$APP/Contents/MacOS/ferrum-paint"
for s in 16 32 64 128 256 512 1024; do "$BIN" --write-icon "$ICONSET/p$s.png" $s; done
cp "$ICONSET/p16.png"   "$ICONSET/icon_16x16.png"
cp "$ICONSET/p32.png"   "$ICONSET/icon_16x16@2x.png"
cp "$ICONSET/p32.png"   "$ICONSET/icon_32x32.png"
cp "$ICONSET/p64.png"   "$ICONSET/icon_32x32@2x.png"
cp "$ICONSET/p128.png"  "$ICONSET/icon_128x128.png"
cp "$ICONSET/p256.png"  "$ICONSET/icon_128x128@2x.png"
cp "$ICONSET/p256.png"  "$ICONSET/icon_256x256.png"
cp "$ICONSET/p512.png"  "$ICONSET/icon_256x256@2x.png"
cp "$ICONSET/p512.png"  "$ICONSET/icon_512x512.png"
cp "$ICONSET/p1024.png" "$ICONSET/icon_512x512@2x.png"
rm "$ICONSET"/p*.png
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/FerrumPaint.icns"
rm -rf "$ICONSET"

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Ferrum Paint</string>
  <key>CFBundleDisplayName</key><string>Ferrum Paint</string>
  <key>CFBundleIdentifier</key><string>io.github.tlorne96.ferrumpaint</string>
  <key>CFBundleExecutable</key><string>ferrum-paint</string>
  <key>CFBundleIconFile</key><string>FerrumPaint</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.graphics-design</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
cp THIRD_PARTY_NOTICES.md "$APP/Contents/Resources/" || true
# ad-hoc signature (needed for Apple Silicon to run the binary; not a notarised developer signature)
codesign --force --deep -s - "$APP"

STAGE=dist/macos/dmg && mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
mkdir -p dist
hdiutil create -volname "Ferrum Paint" -srcfolder "$STAGE" -ov -format UDZO "dist/FerrumPaint-$VERSION-macOS.dmg"
ls -la dist
