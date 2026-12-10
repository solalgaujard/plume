#!/bin/bash
# End-to-end check of a dictation on a Mac, without a microphone: a WAV file is fed to the real app, the
# dictation key is pressed by script, and the text is read back from a small test window.
#
#   scripts/e2e-mac/dictate.sh <speech.wav> <seconds to hold the key> <folder with the model files>
#
# The model has just been loaded when the key is pressed, so it is taken as warm and not woken. To see the
# wake-up in the log ("whisper woken"), run with PLUME_WAKE_AFTER=0.
#
# It runs Plume on a data folder of its own (never your data), with the right Command key as dictation key so
# that an installed Plume listening to Fn is left alone. The terminal you run it from needs the Accessibility
# permission (to press the key). It takes the keyboard focus for a few seconds: do not type meanwhile.
# No AppleScript towards other apps: that would raise a system permission prompt.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; ROOT="$HERE/../.."
WAV="${1:?speech.wav}"; HOLD="${2:?seconds}"; MODELS="${3:?folder with ggml-*.bin}"
BIN="${PLUME_BIN:-$ROOT/target/release/plume}"
WORK="${PLUME_E2E_DIR:-${TMPDIR:-/tmp}/plume-e2e}"
mkdir -p "$WORK/data/models"
[ -f "$WORK/data/settings.json" ] || echo '{"hotkey":"rightCommand","engine":"off","polishEngine":"off","autoReview":false,"language":"fr"}' > "$WORK/data/settings.json"
for f in "$MODELS"/ggml-*.bin; do ln -sf "$f" "$WORK/data/models/"; done
pkill -f "$BIN" 2>/dev/null || true
rm -f "$WORK/field.txt" "$WORK/data/logs/dictee.log"
PLUME_DATA_DIR="$WORK/data" PLUME_PILL_LIFT=140 PLUME_FEED_WAV="$WAV" "$BIN" --hidden > "$WORK/plume.log" 2>&1 &
for _ in $(seq 1 60); do grep -q "whisper ready" "$WORK/data/logs/dictee.log" 2>/dev/null && break; sleep 0.5; done
( swift "$HERE/textwin.swift" "$WORK/field.txt" "$(echo "$HOLD + 14" | bc)" "${4:-}" & )
sleep 4
swift "$HERE/key.swift" down
sleep "$HOLD"
swift "$HERE/key.swift" up
sleep 7
pkill -f "$BIN" || true
echo "text in the field: $(cat "$WORK/field.txt" 2>/dev/null)"
grep -E "dictation|whisper ready" "$WORK/data/logs/dictee.log" | sed 's/.*"msg":"\([^"]*\)".*/  log: \1/'
