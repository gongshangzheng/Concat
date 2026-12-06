#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VENV="${CONCAT_MODEL_AB_VENV:-/Volumes/LEGION_PSSD/toolchain/venvs/concat-model-ab}"
MODELSCOPE_CACHE="${MODELSCOPE_CACHE:-/Volumes/LEGION_PSSD/toolchain/models/modelscope}"
PYPI_MIRROR="${PYPI_MIRROR:-https://pypi.tuna.tsinghua.edu.cn/simple}"
export MODELSCOPE_CACHE
export CONCAT_MODEL_AB_ROOT="$ROOT"
export TQDM_DISABLE=1

mkdir -p "$ROOT/fixtures" "$ROOT/work" "$MODELSCOPE_CACHE"
if [[ -z "${CONCAT_MODEL_AB_LOGGED:-}" ]]; then
  export CONCAT_MODEL_AB_LOGGED=1
  bash "${BASH_SOURCE[0]}" "$@" 2>&1 | tee -a "$ROOT/download.log"
  exit "${PIPESTATUS[0]}"
fi
printf '=== %s ===\n' "$(date '+%Y-%m-%d %H:%M:%S')"

if [[ ! -x "$VENV/bin/python" ]]; then
  python3 -m venv "$VENV"
  "$VENV/bin/python" -m pip install --upgrade pip -i "$PYPI_MIRROR"
  "$VENV/bin/pip" install -r "$ROOT/requirements.txt" -i "$PYPI_MIRROR"
fi

"$VENV/bin/python" - <<'PY'
import importlib.util
import sys

required = ["funasr", "modelscope", "numpy", "soundfile", "torch", "torchaudio"]
missing = [name for name in required if importlib.util.find_spec(name) is None]
if missing:
    sys.exit(f"experiment environment is incomplete: {', '.join(missing)}")
print("experiment environment: ok")
PY

{
  printf '%s\n' "network probes"
  for url in https://modelscope.cn https://hf-mirror.com https://pypi.tuna.tsinghua.edu.cn/simple; do
    status="$(curl -L -I -sS -o /dev/null -w '%{http_code}' --max-time 20 "$url" || true)"
    printf '%s %s\n' "$status" "$url"
  done
} | tee "$ROOT/work/network.txt"

if [[ ! -f "$ROOT/fixtures/sample.wav" ]]; then
  command -v say >/dev/null
  command -v ffmpeg >/dev/null
  text="$(tr -d '\n' < "$ROOT/fixtures/reference.txt")"
  say -v Tingting -r 170 -o "$ROOT/work/sample.aiff" "$text"
  ffmpeg -hide_banner -loglevel error -y -i "$ROOT/work/sample.aiff" \
    -af "apad=whole_dur=20,atrim=0:20" -ar 16000 -ac 1 -c:a pcm_s16le \
    "$ROOT/fixtures/sample.wav"
fi

sample_duration="$(ffprobe -v error -show_entries format=duration -of default=nw=1:nk=1 "$ROOT/fixtures/sample.wav")"
printf 'sample duration: %s s\n' "$sample_duration"

"$VENV/bin/python" - <<'PY'
import hashlib
import os
import pkgutil
import sys
from pathlib import Path

pkgutil.walk_packages = lambda *args, **kwargs: iter(())
from funasr import AutoModel
import funasr.frontends.wav_frontend
import funasr.models.ct_transformer.model
import funasr.models.bicif_paraformer.cif_predictor
import funasr.models.fsmn_vad_streaming.encoder
import funasr.models.fsmn_vad_streaming.model
import funasr.models.monotonic_aligner.model
import funasr.models.normalize.global_mvn
import funasr.models.normalize.utterance_mvn
import funasr.models.paraformer.decoder
import funasr.models.paraformer.model
import funasr.models.sanm.encoder
import funasr.models.sense_voice.model
import funasr.models.specaug.specaug
import funasr.models.transformer.decoder
import funasr.models.transformer.encoder
import funasr.tokenizer.char_tokenizer
import funasr.tokenizer.hf_tokenizer
import funasr.tokenizer.sentencepiece_tokenizer
import funasr.tokenizer.whisper_tokenizer

root = Path(os.environ["CONCAT_MODEL_AB_ROOT"])
cache = Path(os.environ["MODELSCOPE_CACHE"])
models = [
    ("sensevoice", "iic/SenseVoiceSmall", None),
    ("paraformer", "iic/speech_paraformer-large_asr_nat-zh-cn-16k-common-vocab8404-pytorch", "v2.0.4"),
    ("fsmn-vad", "iic/speech_fsmn_vad_zh-cn-16k-common-pytorch", "v2.0.4"),
    ("ct-punc", "iic/punc_ct-transformer_zh-cn-common-vocab272727-pytorch", "v2.0.4"),
    ("fa-zh", "iic/speech_timestamp_prediction-v1-16k-offline", "v2.0.4"),
]

paths = []
for label, model_id, revision in models:
    display_revision = revision or "master"
    snapshot = (
        cache / "models" / model_id.replace("/", "--") / "snapshots" / display_revision
    )
    if (snapshot / "config.yaml").is_file() and (snapshot / "model.pt").is_file():
        print(f"cached {label}: {snapshot}", flush=True)
        paths.append(snapshot.resolve())
        continue
    print(f"fetching {label}: {model_id}@{display_revision}", flush=True)
    kwargs = {"model": model_id, "device": "cpu", "disable_update": True}
    if revision:
        kwargs["model_revision"] = revision
    model = AutoModel(**kwargs)
    path = Path(model.model_path).resolve()
    if not path.is_dir():
        sys.exit(f"{label}: model path does not exist: {path}")
    print(f"  {path}", flush=True)
    paths.append(path)

lines = []
for path in sorted(set(paths)):
    for file in sorted(p for p in path.rglob("*") if p.is_file()):
        digest = hashlib.sha256()
        with file.open("rb") as handle:
            for chunk in iter(lambda: handle.read(1024 * 1024), b""):
                digest.update(chunk)
        lines.append(f"{digest.hexdigest()}  {file.relative_to(cache)}")

manifest = root / "model-sha256.txt"
current = "\n".join(lines) + "\n"
if manifest.exists() and manifest.read_text() != current:
    sys.exit(f"model checksum mismatch: {manifest}")
manifest.write_text(current)
print(f"model manifest: {manifest} ({len(lines)} files)")
PY

printf 'models ready under %s\n' "$MODELSCOPE_CACHE"
