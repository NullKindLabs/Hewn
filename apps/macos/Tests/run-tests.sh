#!/usr/bin/env bash
set -euo pipefail

# Runs pure, non-interactive delivery-policy tests. No UI, Accessibility prompts,
# hardware, or clipboard access is required.
APP_DIR="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="$APP_DIR/.build/policy-tests"
mkdir -p "$OUT_DIR"
BIN="$OUT_DIR/DeliveryPolicyTests"

swiftc -O \
  "$APP_DIR/Sources/HewnApp/TranscriptPrefix.swift" \
  "$APP_DIR/Sources/HewnApp/Models.swift" \
  "$APP_DIR/Sources/HewnApp/DeliveryPolicy.swift" \
  "$APP_DIR/Sources/HewnApp/DictationGesture.swift" \
  "$APP_DIR/Sources/HewnApp/RecordingCueWave.swift" \
  "$APP_DIR/Sources/HewnApp/PromptEngine.swift" \
  "$APP_DIR/Sources/HewnApp/IndicatorModel.swift" \
  "$APP_DIR/Sources/HewnApp/HistoryModel.swift" \
  "$APP_DIR/Sources/HewnApp/HotkeyState.swift" \
  "$APP_DIR/Sources/HewnApp/LatencyDiagnostics.swift" \
  "$APP_DIR/Tests/DeliveryPolicyTests/main.swift" \
  -o "$BIN"

"$BIN"

if [[ "$(uname -s)" == Darwin ]]; then
  clang -O2 -fobjc-arc -fmodules -c \
    "$APP_DIR/Sources/HewnAudioShim/HewnAudioShim.m" \
    -I"$APP_DIR/Sources/HewnAudioShim/include" \
    -o "$OUT_DIR/HewnAudioShim.o"
  swiftc -O -swift-version 6 \
    -import-objc-header "$APP_DIR/Sources/HewnAudioShim/include/HewnAudioShim.h" \
    "$APP_DIR/Sources/HewnApp/RecordingSegments.swift" \
    "$APP_DIR/Sources/HewnApp/AudioRecorder.swift" \
    "$APP_DIR/Tests/RecordingSegmentsTests/main.swift" \
    "$OUT_DIR/HewnAudioShim.o" \
    -o "$OUT_DIR/RecordingSegmentsTests"
  "$OUT_DIR/RecordingSegmentsTests"
fi

if [[ "$(uname -s)" == Darwin ]]; then
  swiftc -swift-version 6 "$APP_DIR/Sources/HewnApp/DraftField.swift" \
    "$APP_DIR/Tests/DraftFieldTests/main.swift" -o "$OUT_DIR/DraftFieldTests"
  "$OUT_DIR/DraftFieldTests"
fi
