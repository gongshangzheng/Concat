#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Jareer Abdullah
#
# Builds the voice and BGM the ducking demo uses: three readings of one
# CC0 voice reference with 800 ms of silence between them, and a pad whose
# level sits 16 dB under the voice. The result is about 31 s of speech with
# long pauses, enough to see both the duck and the recovery.
#
# Everything is written under target/vedit-audio-ducking by default, so a
# rebuild never depends on /tmp surviving. `--out` moves it elsewhere.

set -euo pipefail

CRATE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC_ROOT="$(cd "$CRATE/../.." && pwd)"
ROOT="${CARGO_TARGET_DIR:-$SRC_ROOT/target}"
OUT="$ROOT/vedit-audio-ducking"
VOICE="$SRC_ROOT/crates/concat-speech/voices/ruth-golding.flac"
SILENCE=0.8

while [[ $# -gt 0 ]]; do
  case "$1" in
    --out)
      OUT="$2"
      shift 2
      ;;
    --voice)
      VOICE="$2"
      shift 2
      ;;
    *)
      echo "unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

for tool in ffmpeg ffprobe; do
  command -v "$tool" >/dev/null || {
    echo "missing $tool" >&2
    exit 1
  }
done
[[ -f "$VOICE" ]] || {
  echo "voice fixture not found: $VOICE" >&2
  exit 1
}

rm -rf "$OUT"
mkdir -p "$OUT"

ffmpeg -y -v error -i "$VOICE" -ar 48000 -ac 1 -c:a pcm_s16le "$OUT/unit.wav"
ffmpeg -y -v error -f lavfi -i "anullsrc=r=48000:cl=mono" -t "$SILENCE" -c:a pcm_s16le "$OUT/silence.wav"

cat > "$OUT/concat.txt" <<EOF
file '$OUT/unit.wav'
file '$OUT/silence.wav'
file '$OUT/unit.wav'
file '$OUT/silence.wav'
file '$OUT/unit.wav'
EOF
ffmpeg -y -v error -f concat -safe 0 -i "$OUT/concat.txt" -c:a pcm_s16le "$OUT/voice.wav"

DURATION="$(ffprobe -v error -show_entries format=duration -of default=nw=1:nk=1 "$OUT/voice.wav")"
BGM_EXPR='0.05*sin(2*PI*220*t)+0.045*sin(2*PI*277.18*t)+0.04*sin(2*PI*329.63*t)+0.03*sin(2*PI*110*t)'
ffmpeg -y -v error \
  -f lavfi -i "aevalsrc=${BGM_EXPR}:s=48000:d=${DURATION}" \
  -af 'tremolo=f=5:d=0.22,lowpass=f=1400,volume=-16dB' \
  -ac 2 -c:a pcm_s16le "$OUT/bgm.wav"

ffmpeg -nostats -i "$OUT/voice.wav" -af ebur128=peak=true -f null - > /dev/null 2> "$OUT/voice-ebur128.txt"
ffmpeg -nostats -i "$OUT/bgm.wav" -af ebur128=peak=true -f null - > /dev/null 2> "$OUT/bgm-ebur128.txt"

echo "$OUT"
