#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
MACOS_DIR="$ROOT/apps/macos"
BUILD_DIR="$MACOS_DIR/dist"
APP_BUNDLE="$BUILD_DIR/Afterquill.app"
DMG_STAGING="$BUILD_DIR/dmg-staging"
VERSION="${HEWN_VERSION:-0.1.0-alpha.3}"
DMG_NAME="Afterquill-${VERSION}-macos-arm64-unsigned.dmg"
ZIP_NAME="Afterquill-${VERSION}-macos-arm64-unsigned.zip"
DMG_PATH="$BUILD_DIR/$DMG_NAME"
ZIP_PATH="$BUILD_DIR/$ZIP_NAME"
WORKER_SRC="$ROOT/apps/desktop/src-tauri/resources/worker"


echo "==> Building hewn-ffi static library (release, macOS 13.0+)..."
if [[ -f "$HOME/.cargo/env" ]]; then
  source "$HOME/.cargo/env"
fi
MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --manifest-path "$ROOT/Cargo.toml" -p hewn-ffi --release

echo "==> Building native SwiftUI Afterquill (release, arm64)..."
cd "$MACOS_DIR"
swift build -c release --arch arm64
BIN_PATH="$(swift build -c release --arch arm64 --show-bin-path)/Afterquill"

echo "==> Assembling Afterquill.app..."
rm -rf "$APP_BUNDLE" "$DMG_STAGING" "$DMG_PATH" "$ZIP_PATH" "$DMG_PATH.sha256" "$ZIP_PATH.sha256" "$BUILD_DIR/SHA256SUMS"
mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources/worker"
mkdir -p "$APP_BUNDLE/Contents/Resources/ambitious-prompt"
cp "$ROOT/skills/ambitious-prompt/SKILL.md" "$APP_BUNDLE/Contents/Resources/ambitious-prompt/"
cp "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/Afterquill"
chmod +x "$APP_BUNDLE/Contents/MacOS/Afterquill"
cp "$MACOS_DIR/Info.plist" "$APP_BUNDLE/Contents/Info.plist"

if [[ -n "${HEWN_VERSION:-}" ]]; then
  SHORT_VERSION="${VERSION%%-*}"
  /usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $SHORT_VERSION" "$APP_BUNDLE/Contents/Info.plist"
  /usr/libexec/PlistBuddy -c "Set :CFBundleVersion $VERSION" "$APP_BUNDLE/Contents/Info.plist"
fi

echo "==> Rendering the app icon..."
ICON_TEMP="$(mktemp -d)"
trap 'rm -rf "$ICON_TEMP"' EXIT
mkdir "$ICON_TEMP/Afterquill.iconset"
swiftc -target arm64-apple-macosx13.0 Sources/HewnApp/{AfterquillMark,AppIcon}.swift \
  scripts/RenderIcon.swift -o "$ICON_TEMP/render"
"$ICON_TEMP/render" "$ICON_TEMP/Afterquill.iconset"
iconutil -c icns "$ICON_TEMP/Afterquill.iconset" -o "$APP_BUNDLE/Contents/Resources/icon.icns"

if [[ -d "$WORKER_SRC" ]]; then
  cp -R "$WORKER_SRC/"* "$APP_BUNDLE/Contents/Resources/worker/"
  chmod +x "$APP_BUNDLE/Contents/Resources/worker/whisper-cli" "$APP_BUNDLE/Contents/Resources/worker/llama-completion" 2>/dev/null || true
else
  echo "WARNING: worker directory not found at $WORKER_SRC" >&2
fi

echo "==> Ad-hoc signing Afterquill.app..."
codesign --force --deep --sign - "$APP_BUNDLE"
codesign --verify --deep --strict "$APP_BUNDLE"

echo "==> Verifying binary linkage..."
if otool -L "$APP_BUNDLE/Contents/MacOS/Afterquill" | tail -n +2 | grep -vE '^\s+(/System/|/usr/lib/)'; then
  echo "ERROR: Afterquill binary links non-system libraries!" >&2
  exit 1
fi

echo "==> Creating $DMG_NAME..."
mkdir -p "$DMG_STAGING"
cp -R "$APP_BUNDLE" "$DMG_STAGING/"
ln -s /Applications "$DMG_STAGING/Applications"
hdiutil create \
  -volname "Afterquill" \
  -srcfolder "$DMG_STAGING" \
  -ov \
  -format UDZO \
  "$DMG_PATH"
rm -rf "$DMG_STAGING"

echo "==> Creating $ZIP_NAME..."
ditto -c -k --keepParent "$APP_BUNDLE" "$ZIP_PATH"

echo "==> Writing SHA-256 checksums..."
(
  cd "$BUILD_DIR"
  shasum -a 256 "$DMG_NAME" > "$DMG_NAME.sha256"
  shasum -a 256 "$ZIP_NAME" > "$ZIP_NAME.sha256"
  shasum -a 256 "$DMG_NAME" "$ZIP_NAME" > SHA256SUMS
)

echo "==> Done!"
ls -lh "$BUILD_DIR/$DMG_NAME" "$BUILD_DIR/$ZIP_NAME" "$BUILD_DIR/SHA256SUMS"
cat "$BUILD_DIR/SHA256SUMS"
