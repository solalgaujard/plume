#!/bin/bash
# A whole dictation in the real app on a Mac, without a microphone: the app hears a WAV file, a script presses the
# dictation key, and the text is read back from a small test window.
#
#   scripts/e2e-mac/dictate.sh <speech.wav, or - for the microphone> <seconds to hold the key> <folder with the model>
#
# Plume runs on data of its own, never yours, with the right Command key, so that an installed Plume listening to Fn
# is left alone. The terminal needs the Accessibility permission, to press the key. The test takes the keyboard for a
# few seconds: do not type meanwhile.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
WAV="${1:?speech.wav}"; HOLD="${2:?seconds}"; MODELS="$(cd "${3:?folder with ggml-*.bin}" && pwd)"
BIN="${PLUME_BIN:-$HERE/../../target/release/plume}"
WORK="${PLUME_E2E_DIR:-${TMPDIR:-/tmp}/plume-e2e}"
LOG="$WORK/data/logs/plume.log"
mkdir -p "$WORK/data/models"
echo '{"hotkey":"rightCommand","engine":"off","polishEngine":"off","autoReview":false,"idlePill":false}' > "$WORK/data/settings.json"
for f in "$MODELS"/ggml-*.bin; do ln -sf "$f" "$WORK/data/models/"; done
rm -f "$WORK/field.txt" "$LOG"
[ "$WAV" = - ] || export PLUME_FEED_WAV="$WAV"
PLUME_DATA_DIR="$WORK/data" PLUME_PILL_LIFT=140 "$BIN" --hidden > "$WORK/plume.out" 2>&1 &
PLUME=$!
trap 'kill $PLUME 2>/dev/null || true' EXIT
for _ in $(seq 1 60); do grep -q "listening to the dictation key" "$LOG" 2>/dev/null && break; sleep 0.5; done
( swift "$HERE/textwin.swift" "$WORK/field.txt" "$(echo "$HOLD + 14" | bc)" "${4:-}" & )
sleep 4
swift "$HERE/key.swift" down
sleep "$HOLD"
swift "$HERE/key.swift" up
sleep 5
echo "text in the field: $(cat "$WORK/field.txt" 2>/dev/null)"
sed 's/.*"msg":"\([^"]*\)".*/  log: \1/' "$LOG"
