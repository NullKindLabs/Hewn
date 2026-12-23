#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
MACOS_DIR="$ROOT/apps/macos"
BUILD_DIR="$MACOS_DIR/dist"
APP_BUNDLE="$BUILD_DIR/Hewn.app"
DMG_STAGING="$BUILD_DIR/dmg-staging"
DMG_PATH="$BUILD_DIR/Hewn_0.1.0_aarch64.dmg"
WORKER_SRC="$ROOT/apps/desktop/src-tauri/resources/worker"
ICON_SRC="$ROOT/apps/desktop/src-tauri/icons/icon.icns"

echo "==> Building hewn-ffi static library (release)..."
if [[ -f "$HOME/.cargo/env" ]]; then
  source "$HOME/.cargo/env"
fi
cargo build --manifest-path "$ROOT/Cargo.toml" -p hewn-ffi --release

echo "==> Building native SwiftUI HewnApp (release)..."
cd "$MACOS_DIR"
swift build -c release --arch arm64
BIN_PATH="$(swift build -c release --arch arm64 --show-bin-path)/Hewn"

echo "==> Assembling Hewn.app..."
rm -rf "$APP_BUNDLE" "$DMG_STAGING" "$DMG_PATH"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources/worker"
cp "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/Hewn"
chmod +x "$APP_BUNDLE/Contents/MacOS/Hewn"
cp "$MACOS_DIR/Info.plist" "$APP_BUNDLE/Contents/Info.plist"

if [[ -f "$ICON_SRC" ]]; then
  cp "$ICON_SRC" "$APP_BUNDLE/Contents/Resources/icon.icns"
fi

if [[ -d "$WORKER_SRC" ]]; then
  cp -R "$WORKER_SRC/"* "$APP_BUNDLE/Contents/Resources/worker/"
  chmod +x "$APP_BUNDLE/Contents/Resources/worker/whisper-cli" "$APP_BUNDLE/Contents/Resources/worker/llama-completion" 2>/dev/null || true
else
  echo "WARNING: worker directory not found at $WORKER_SRC" >&2
fi

echo "==> Ad-hoc signing Hewn.app..."
codesign --force --deep --sign - "$APP_BUNDLE"
codesign --verify --deep --strict "$APP_BUNDLE"

echo "==> Creating Hewn_0.1.0_aarch64.dmg..."
mkdir -p "$DMG_STAGING"
cp -R "$APP_BUNDLE" "$DMG_STAGING/"
ln -s /Applications "$DMG_STAGING/Applications"
hdiutil create \
  -volname "Hewn" \
  -srcfolder "$DMG_STAGING" \
  -ov \
  -format UDZO \
  "$DMG_PATH"

rm -rf "$DMG_STAGING"

echo "==> Done!"
ls -lh "$APP_BUNDLE" "$DMG_PATH"
shasum -a 256 "$DMG_PATH"
