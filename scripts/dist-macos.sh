#!/usr/bin/env bash
# Build a universal (Apple Silicon + Intel) release binary and assemble
# PdfMate.app. Requires the Rust targets below and CMake (for mupdf-sys).
#
# Usage:
#   ./scripts/dist-macos.sh
#   MACOS_IDENTIFY="Developer ID Application: NAME (TEAMID)" ./scripts/dist-macos.sh  # ad-hoc sign if unset
set -euo pipefail

cd "$(dirname "$0")/.."

APP_NAME="PdfMate"
BUNDLE_ID="$(sed -n 's/^identifier *= *"\(.*\)"/\1/p' Cargo.toml | head -1)"
VERSION="$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)"
OUT_DIR="dist/macos"
APP_DIR="$OUT_DIR/$APP_NAME.app"
MACOS_DIR="$APP_DIR/Contents/MacOS"
RES_DIR="$APP_DIR/Contents/Resources"

rustup target add aarch64-apple-darwin x86_64-apple-darwin

echo "==> Building universal release binary (this compiles mupdf twice)..."
cargo build --release --target aarch64-apple-darwin
cargo build --release --target x86_64-apple-darwin

BIN_ARM="target/aarch64-apple-darwin/release/pdfmate"
BIN_X86="target/x86_64-apple-darwin/release/pdfmate"

mkdir -p "$OUT_DIR"

echo "==> Assembling $APP_NAME.app..."
rm -rf "$APP_DIR"
mkdir -p "$MACOS_DIR" "$RES_DIR"

cat > "$APP_DIR/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <key>CFBundleDisplayName</key><string>$APP_NAME</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleExecutable</key><string>$APP_NAME</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>PDF Document</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Default</string>
      <key>LSItemContentTypes</key>
      <array>
        <string>com.adobe.pdf</string>
      </array>
      <key>CFBundleTypeExtensions</key>
      <array>
        <string>pdf</string>
      </array>
      <key>CFBundleTypeMIMETypes</key>
      <array>
        <string>application/pdf</string>
      </array>
    </dict>
  </array>
  <key>LSMinimumSystemVersion</key><string>10.15</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSRequiresAquaSystemAppearance</key><false/>
</dict>
</plist>
PLIST

lipo -create -output "$MACOS_DIR/$APP_NAME" "$BIN_ARM" "$BIN_X86"
chmod +x "$MACOS_DIR/$APP_NAME"

# Optional icon: place assets/icon.icns to include it.
if [ -f "assets/icon.icns" ]; then
  cp "assets/icon.icns" "$RES_DIR/$APP_NAME.icns"
  /usr/libexec/PlistBuddy -c "Add :CFBundleIconFile string $APP_NAME" "$APP_DIR/Contents/Info.plist"
fi

echo "==> Signing..."
if [ -n "${MACOS_IDENTIFY:-}" ]; then
  codesign --force --deep --options runtime --sign "$MACOS_IDENTIFY" "$APP_DIR"
else
  codesign --force --deep --sign - "$APP_DIR"
fi

echo "==> Zipping..."
cd "$OUT_DIR"
zip -q -r "$APP_NAME-$VERSION-macos-universal.zip" "$APP_NAME.app"
cd - >/dev/null

echo "Done: $OUT_DIR/$APP_NAME.app and $APP_NAME-$VERSION-macos-universal.zip"
