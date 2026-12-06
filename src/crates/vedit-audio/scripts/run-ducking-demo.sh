#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Jareer Abdullah
#
# The end-to-end ducking comparison:
#
# 1. a Concat project with the voice and BGM on separate lanes;
# 2. `vedit-audio duck` writes a batch of BGM volume keys;
# 3. the batch is applied through the real API, undone, redone, exported;
# 4. the same voice and BGM go through the existing FFmpeg sidechain
#    pipeline;
# 5. both BGM stems are measured against the source BGM.
#
# It prints the directory holding every artifact: A-keyframes.mp4,
# B-external.wav, C-unducked.wav, the BGM stems, logs, and JSON reports.

set -euo pipefail

CRATE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC_ROOT="$(cd "$CRATE/../.." && pwd)"
ROOT="${CARGO_TARGET_DIR:-$SRC_ROOT/target}"
OUT="${1:-$ROOT/vedit-audio-ducking}"
CLI="${CONCAT_CLI:-$ROOT/quick/concat-cli}"
VEDIT_AUDIO="${VEDIT_AUDIO:-$ROOT/quick/vedit-audio}"
PROJECT="$OUT/projects/duck-demo"
EXTERNAL_SKILL="${EXTERNAL_SKILL:-/Users/zhengxinyu/code/vedit/.agents/skills/audio-sfx-ducking/scripts/mix-ducking.mjs}"
SIDECHAIN_THRESHOLD="${SIDECHAIN_THRESHOLD:-0.02}"
SIDECHAIN_RATIO="${SIDECHAIN_RATIO:-8}"

for tool in ffmpeg ffprobe jq node; do
  command -v "$tool" >/dev/null || {
    echo "missing $tool" >&2
    exit 1
  }
done
[[ -x "$CLI" ]] || {
  echo "concat-cli not found: $CLI" >&2
  exit 1
}
[[ -x "$VEDIT_AUDIO" ]] || {
  echo "vedit-audio not found: $VEDIT_AUDIO (cargo build -p vedit-audio --profile quick)" >&2
  exit 1
}
[[ -f "$OUT/voice.wav" ]] || bash "$CRATE/scripts/make-fixture.sh" --out "$OUT" >/dev/null

DURATION="$(ffprobe -v error -show_entries format=duration -of default=nw=1:nk=1 "$OUT/voice.wav")"
FADE_IN=0.4
FADE_OUT=0.8

create_project() {
  rm -rf "$PROJECT"
  mkdir -p "$OUT/projects"
  {
    jq -nc --arg loc "$OUT/projects" --arg name "duck-demo" \
      '{jsonrpc:"2.0",id:1,method:"project.create",params:{location:$loc,name:$name,video:{width:640,height:360,rateNum:30,rateDen:1}}}'
    jq -nc --arg path "$PROJECT" \
      '{jsonrpc:"2.0",id:2,method:"project.save",params:{path:$path}}'
  } | "$CLI" api > "$OUT/create.log"
}

import_file() {
  local file="$1"
  {
    jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:1,method:"project.open",params:{path:$path}}'
    jq -nc --arg path "$PROJECT" --arg file "$file" \
      '{jsonrpc:"2.0",id:2,method:"media.import",params:{path:$path,file:$file}}'
    jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:3,method:"project.save",params:{path:$path}}'
  } | "$CLI" api > "$OUT/import-$(basename "$file").log"
  jq -r 'select(.id==2) | .result.createdId' "$OUT/import-$(basename "$file").log"
}

add_clip() {
  local media="$1"
  {
    jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:1,method:"project.open",params:{path:$path}}'
    jq -nc --arg path "$PROJECT" --arg media "$media" \
      '{jsonrpc:"2.0",id:2,method:"edit.apply",params:{path:$path,command:{op:"addClipAtFirstFree",mediaId:$media,start:0}}}'
    jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:3,method:"project.save",params:{path:$path}}'
  } | "$CLI" api > "$OUT/add-clip-$media.log"
  jq -r 'select(.id==2) | .result.createdId' "$OUT/add-clip-$media.log"
}

create_project
VOICE_MEDIA="$(import_file "$OUT/voice.wav")"
BGM_MEDIA="$(import_file "$OUT/bgm.wav")"
VOICE_CLIP="$(add_clip "$VOICE_MEDIA")"
BGM_CLIP="$(add_clip "$BGM_MEDIA")"
VOICE_LANE="$(jq -r --arg id "$VOICE_CLIP" '.items[$id].lane' "$PROJECT/project.concat")"

{
  jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:1,method:"project.open",params:{path:$path}}'
  jq -nc --arg path "$PROJECT" --arg clip "$BGM_CLIP" \
    '{jsonrpc:"2.0",id:2,method:"edit.apply",params:{path:$path,command:{op:"updateClip",clipId:$clip,patch:{fadeIn:0.4,fadeOut:0.8}}}}'
  jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:3,method:"project.save",params:{path:$path}}'
} | "$CLI" api > "$OUT/bgm-fades.log"

"$VEDIT_AUDIO" duck \
  --voice "$OUT/voice.wav" \
  --clip "$BGM_CLIP" \
  --project "$PROJECT" \
  --length "$DURATION" \
  --out "$OUT/keyframes.rpc.json" \
  --report "$OUT/duck-report.json"

{
  jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:1,method:"project.open",params:{path:$path}}'
  jq -c '.id=2' "$OUT/keyframes.rpc.json"
  jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:3,method:"project.get",params:{path:$path}}'
  jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:4,method:"edit.undo",params:{path:$path}}'
  jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:5,method:"project.get",params:{path:$path}}'
  jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:6,method:"edit.redo",params:{path:$path}}'
  jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:7,method:"project.get",params:{path:$path}}'
  jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:8,method:"project.save",params:{path:$path}}'
  jq -nc --arg path "$PROJECT" --arg output "$OUT/A-keyframes.mp4" \
    '{jsonrpc:"2.0",id:9,method:"export.run",params:{path:$path,output:$output,crf:20,preset:"veryfast",width:640,height:360}}'
} | "$CLI" api > "$OUT/keyframes-apply.log"

keys_at() {
  local id="$1"
  jq -r --arg clip "$BGM_CLIP" --argjson id "$id" \
    'select(.id==$id) | .result.project.items[$clip].sound.volume.keys | length' "$OUT/keyframes-apply.log"
}

APPLIED="$(keys_at 3)"
UNDONE="$(keys_at 5)"
REDONE="$(keys_at 7)"
jq -n --argjson applied "$APPLIED" --argjson undone "$UNDONE" --argjson redone "$REDONE" \
  '{keys_after_apply:$applied,keys_after_undo:$undone,keys_after_redo:$redone,one_step:($undone==0 and $redone==$applied)}' \
  > "$OUT/undo.json"

{
  jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:1,method:"project.open",params:{path:$path}}'
  jq -nc --arg path "$PROJECT" --arg lane "$VOICE_LANE" \
    '{jsonrpc:"2.0",id:2,method:"edit.apply",params:{path:$path,command:{op:"setTrackFlag",trackId:$lane,flag:"muted",value:true}}}'
  jq -nc --arg path "$PROJECT" '{jsonrpc:"2.0",id:3,method:"project.save",params:{path:$path}}'
  jq -nc --arg path "$PROJECT" --arg output "$OUT/A-bgm.mp4" \
    '{jsonrpc:"2.0",id:4,method:"export.run",params:{path:$path,output:$output,crf:20,preset:"veryfast",width:640,height:360}}'
} | "$CLI" api > "$OUT/bgm-stem.log"

for pair in "A-keyframes.mp4 A-keyframes.wav" "A-bgm.mp4 A-bgm.wav"; do
  set -- $pair
  ffmpeg -y -v error -i "$OUT/$1" -vn -ar 48000 -ac 2 -c:a pcm_s16le "$OUT/$2"
done

node "$EXTERNAL_SKILL" \
  --voice "$OUT/voice.wav" \
  --bgm "$OUT/bgm.wav" \
  --bgm-db 0 \
  --duck-threshold "$SIDECHAIN_THRESHOLD" \
  --duck-ratio "$SIDECHAIN_RATIO" \
  --duck-attack 80 \
  --duck-release 450 \
  --output "$OUT/B-external.wav" \
  --report "$OUT/B-external-report.json" > "$OUT/B-external.stdout.json"

ffmpeg -y -v error \
  -i "$OUT/bgm.wav" -i "$OUT/voice.wav" \
  -filter_complex "[0:a]atrim=0:${DURATION},asetpts=PTS-STARTPTS,aresample=48000,aformat=channel_layouts=stereo,afade=t=in:st=0:d=${FADE_IN},afade=t=out:st=$(awk -v d="$DURATION" -v f="$FADE_OUT" 'BEGIN{printf "%.3f", d-f}'):d=${FADE_OUT}[bgm];[1:a]aresample=48000,aformat=channel_layouts=stereo[side];[bgm][side]sidechaincompress=threshold=${SIDECHAIN_THRESHOLD}:ratio=${SIDECHAIN_RATIO}:attack=80:release=450[ducked]" \
  -map "[ducked]" -t "$DURATION" -c:a pcm_s16le "$OUT/B-bgm.wav"

ffmpeg -y -v error \
  -i "$OUT/voice.wav" -i "$OUT/bgm.wav" \
  -filter_complex "[0:a]aresample=48000,aformat=channel_layouts=stereo[voice];[1:a]atrim=0:${DURATION},asetpts=PTS-STARTPTS,aresample=48000,aformat=channel_layouts=stereo,afade=t=in:st=0:d=${FADE_IN},afade=t=out:st=$(awk -v d="$DURATION" -v f="$FADE_OUT" 'BEGIN{printf "%.3f", d-f}'):d=${FADE_OUT}[bgm];[voice][bgm]amix=inputs=2:duration=first:normalize=0,alimiter=limit=0.90:level=false[out]" \
  -map "[out]" -t "$DURATION" -c:a pcm_s16le "$OUT/C-unducked.wav"

"$VEDIT_AUDIO" compare \
  --voice "$OUT/voice.wav" \
  --bgm "$OUT/bgm.wav" \
  --keyframe-bgm "$OUT/A-bgm.wav" \
  --external-bgm "$OUT/B-bgm.wav" \
  > "$OUT/comparison.json"

for name in A-keyframes B-external C-unducked; do
  ffmpeg -nostats -i "$OUT/$name.wav" -af ebur128=peak=true -f null - > /dev/null 2> "$OUT/$name-ebur128.txt"
  loudness="$(grep -E 'I: .*LUFS' "$OUT/$name-ebur128.txt" | tail -1 | sed -E 's/.*I: *([-0-9.]+) LUFS.*/\1/')"
  peak="$(grep -E 'Peak: .*dBFS' "$OUT/$name-ebur128.txt" | tail -1 | sed -E 's/.*Peak: *([-0-9.]+) dBFS.*/\1/')"
  jq -n --arg name "$name" --arg lufs "$loudness" --arg peak "$peak" \
    '{name:$name,integrated_lufs:($lufs|tonumber),true_peak_dbfs:($peak|tonumber)}' > "$OUT/$name-loudness.json"
done

jq -s '.' "$OUT"/A-keyframes-loudness.json "$OUT"/B-external-loudness.json "$OUT"/C-unducked-loudness.json > "$OUT/loudness.json"

jq -n \
  --slurpfile duck "$OUT/duck-report.json" \
  --slurpfile undo "$OUT/undo.json" \
  --slurpfile comparison "$OUT/comparison.json" \
  --slurpfile loudness "$OUT/loudness.json" \
  '{duck:$duck[0],undo:$undo[0],comparison:$comparison[0].comparison,loudness:$loudness[0]}' \
  > "$OUT/summary.json"

echo "$OUT"
