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
  "$APP_DIR/Sources/HewnApp/IndicatorModel.swift" \
  "$APP_DIR/Sources/HewnApp/HistoryModel.swift" \
  "$APP_DIR/Sources/HewnApp/HotkeyState.swift" \
  "$APP_DIR/Sources/HewnApp/LatencyDiagnostics.swift" \
  "$APP_DIR/Tests/DeliveryPolicyTests/main.swift" \
  -o "$BIN"

"$BIN"

if [[ "$(uname -s)" == Darwin ]]; then
  swiftc -O -swift-version 6 "$APP_DIR/Sources/HewnApp/RecordingSegments.swift" \
    "$APP_DIR/Sources/HewnApp/AudioRecorder.swift" \
    "$APP_DIR/Tests/RecordingSegmentsTests/main.swift" -o "$OUT_DIR/RecordingSegmentsTests"
  "$OUT_DIR/RecordingSegmentsTests"
fi
