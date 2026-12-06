#!/usr/bin/env python3
"""Check the mirrored Chinese ONNX graphs against the PyTorch originals.

Same clip, same features, two runtimes:

  PyTorch   SenseVoiceSmall's own padded forward -> characters
            Fa-zh's encoder + CIF predictor       -> per-character times
  ONNX      sensevoice-small-model.onnx           -> characters
            fa-zh-model.onnx                      -> per-character times

The characters have to come out identical - that is the transcription the
review tools cut on - and every character's start and end within 50 ms of the
PyTorch answer, which is what those times have to be good for.  Both models'
tensors are compared too, so a mismatch can be told apart from a front-end
mistake.

    verify-chinese-onnx.py --onnx-dir <dir> [--audio clip.wav] [--out report.json]

`--onnx-dir` holds `sensevoice-small-model.onnx`, `fa-zh-model.onnx` and
`sensevoice-small-tokens.txt` (the CTC token list the SenseVoice export
ships); the ModelScope snapshots supply the PyTorch side.  Nothing is
downloaded.

Two things are pinned, because the comparison is otherwise a coin toss:

- **No dither.** FunASR's front end adds zero-mean noise to every fbank frame
  by default (`dither: 1.0`, and neither model's `config.yaml` overrides it).
  One frame in this clip decides between `在` and `再` by 0.08 of a logit, so
  noisy features decode differently run to run.  Both sides get the same
  noise-free features here, which is also what a Rust front end would make.
- **One thread.** Two ONNX Runtime runs with different reduction orders can
  differ by ~1e-4 of a logit, which is the same order as that margin.
"""
from __future__ import annotations

import argparse
import copy
import hashlib
import json
import os
import pkgutil
import re
import sys
from pathlib import Path

os.environ.setdefault("TQDM_DISABLE", "1")
os.environ.setdefault(
    "MODELSCOPE_CACHE", "/Volumes/LEGION_PSSD/toolchain/models/modelscope"
)

pkgutil.walk_packages = lambda *args, **kwargs: iter(())

import numpy as np
import onnxruntime as ort
import soundfile as sf
import torch
from funasr import AutoModel
import funasr.frontends.wav_frontend
import funasr.models.bicif_paraformer.cif_predictor
import funasr.models.monotonic_aligner.model
import funasr.models.normalize.global_mvn
import funasr.models.normalize.utterance_mvn
import funasr.models.sanm.encoder
import funasr.models.sense_voice.model
import funasr.models.specaug.specaug
import funasr.models.transformer.encoder
import funasr.tokenizer.char_tokenizer
import funasr.tokenizer.hf_tokenizer
import funasr.tokenizer.sentencepiece_tokenizer
import funasr.tokenizer.whisper_tokenizer
from funasr.models.bicif_paraformer.cif_predictor import CifPredictorV3Export
from funasr.utils.load_utils import extract_fbank, load_audio_text_image_video
from funasr.utils.postprocess_utils import sentence_postprocess
from funasr.utils.timestamp_tools import ts_prediction_lfr6_standard

SENSEVOICE_DIR = "iic--SenseVoiceSmall"
SENSEVOICE_REVISION = "master"
ALIGNER_DIR = "iic--speech_timestamp_prediction-v1-16k-offline"
ALIGNER_REVISION = "v2.0.4"

# What a character time may differ by: a Fa-zh frame is 60 ms, and the clip is
# cut to the frame, so half a frame is the useful bound.
TOLERANCE_MS = 50.0


def clean_text(text: str) -> str:
    """The A/B experiment's reading of a transcript: tags and emoji out."""
    text = re.sub(r"<\|[^|]+\|>", "", text)
    text = re.sub(r"[\U0001F000-\U0001FAFF\u2600-\u27BF]", "", text)
    return text.strip()


def is_content_char(char: str) -> bool:
    return bool(re.fullmatch(r"[\u3400-\u9fffA-Za-z0-9]", char))


def content_chars(text: str) -> list[str]:
    return [char for char in text if is_content_char(char)]


def snapshot(cache: Path, name: str, revision: str) -> Path:
    path = cache / "models" / name / "snapshots" / revision
    if not (path / "model.pt").exists():
        raise SystemExit(f"missing PyTorch snapshot: {path}")
    return path


def load_token_list(path: Path) -> list[str]:
    """`tokens.txt`: one `<piece> <id>` per line, the CTC output vocabulary."""
    tokens: list[str] = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        token, _, index = line.rpartition(" ")
        index = int(index)
        if index != len(tokens):
            raise SystemExit(f"{path}: token {token!r} has id {index}, expected {len(tokens)}")
        tokens.append(token)
    return tokens


def greedy_ctc(logits: np.ndarray, frames: int, tokens: list[str], blank: int = 0) -> str:
    """The decoder SenseVoice's own inference does: argmax, collapse, drop blank."""
    ids = logits[0, :frames, :].argmax(axis=-1)
    kept: list[int] = []
    previous = None
    for index in ids.tolist():
        if index != previous and index != blank:
            kept.append(index)
        previous = index
    return "".join(tokens[i] for i in kept)


def noise_free(frontend):
    """A copy of a FunASR front end that does not dither."""
    frontend = copy.deepcopy(frontend)
    if hasattr(frontend, "dither"):
        frontend.dither = 0.0
    return frontend


def sound_features(frontend, audio_path: Path):
    audio, rate = sf.read(str(audio_path), dtype="float32")
    if rate != 16000:
        raise SystemExit(f"{audio_path} is {rate} Hz, the front end wants 16 kHz")
    if audio.ndim != 1:
        raise SystemExit(f"{audio_path} is not mono")
    speech, speech_lengths = extract_fbank([audio], data_type="sound", frontend=frontend)
    return speech, speech_lengths


def aligner_token_ids(aligner, audio_path: Path, text: str) -> list[int]:
    _, token_ids = load_audio_text_image_video(
        [(str(audio_path), text)],
        fs=16000,
        data_type=("sound", "text"),
        tokenizer=aligner.kwargs["tokenizer"],
    )
    return token_ids[0]


def timestamps(alphas: np.ndarray, peaks: np.ndarray, frames: int, tokens: list[str]):
    """FunASR's own reading of the CIF peaks, into per-character times."""
    if isinstance(alphas, np.ndarray):
        alphas = torch.from_numpy(alphas)
        peaks = torch.from_numpy(peaks)
    _, times = ts_prediction_lfr6_standard(
        alphas[: frames * 3], peaks[: frames * 3], copy.copy(tokens)
    )
    _, posted, _ = sentence_postprocess(tokens, times)
    return [[float(start), float(end)] for start, end in posted]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--onnx-dir", required=True, type=Path)
    parser.add_argument(
        "--audio",
        type=Path,
        default=Path("experiments/model-ab/fixtures/sample.wav"),
    )
    parser.add_argument("--out", type=Path)
    parser.add_argument("--threads", type=int, default=1)
    args = parser.parse_args()

    torch.set_num_threads(args.threads)
    options = ort.SessionOptions()
    options.intra_op_num_threads = args.threads
    options.inter_op_num_threads = 1

    cache = Path(os.environ["MODELSCOPE_CACHE"])
    onnx_dir = args.onnx_dir
    for name in ("sensevoice-small-model.onnx", "fa-zh-model.onnx", "sensevoice-small-tokens.txt"):
        if not (onnx_dir / name).exists():
            raise SystemExit(f"missing {onnx_dir / name}")

    sensevoice = AutoModel(
        model=str(snapshot(cache, SENSEVOICE_DIR, SENSEVOICE_REVISION)),
        device="cpu",
        disable_update=True,
        disable_pbar=True,
        disable_log=True,
    )
    aligner = AutoModel(
        model=str(snapshot(cache, ALIGNER_DIR, ALIGNER_REVISION)),
        device="cpu",
        disable_update=True,
        disable_pbar=True,
        disable_log=True,
    )
    sv_model = sensevoice.model.eval()
    fa_model = aligner.model.eval()
    sv_frontend = noise_free(sensevoice.kwargs["frontend"])
    fa_frontend = noise_free(aligner.kwargs["frontend"])
    tokens = load_token_list(onnx_dir / "sensevoice-small-tokens.txt")

    sv_session = ort.InferenceSession(
        str(onnx_dir / "sensevoice-small-model.onnx"), options, providers=["CPUExecutionProvider"]
    )
    meta = dict(sv_session.get_modelmeta().custom_metadata_map)
    language = int(meta["lang_zh"])
    text_norm = int(meta["with_itn"])

    # ── SenseVoice: characters ──────────────────────────────────────────
    speech, speech_lengths = sound_features(sv_frontend, args.audio)
    with torch.no_grad():
        queries = torch.cat(
            (
                sv_model.embed(torch.LongTensor([[language]])),
                sv_model.embed(torch.LongTensor([[1, 2]])),
                sv_model.embed(torch.LongTensor([[text_norm]])),
            ),
            dim=1,
        )
        encoder_out, encoder_out_lens = sv_model.encoder(
            torch.cat((queries, speech), dim=1), speech_lengths + 4
        )
        torch_logits = sv_model.ctc.ctc_lo(encoder_out).numpy()
    frames = int(encoder_out_lens[0])
    text_torch = clean_text(greedy_ctc(torch_logits, frames, tokens))

    onnx_logits = sv_session.run(
        ["logits"],
        {
            "x": speech.numpy(),
            "x_length": speech_lengths.numpy().astype(np.int32),
            "language": np.array([language], dtype=np.int32),
            "text_norm": np.array([text_norm], dtype=np.int32),
        },
    )[0]
    text_onnx = clean_text(greedy_ctc(onnx_logits, frames, tokens))
    chars_torch = content_chars(text_torch)
    chars_onnx = content_chars(text_onnx)
    logit_gap = float(np.max(np.abs(torch_logits - onnx_logits)))
    argmax_mismatches = int((torch_logits[0].argmax(-1) != onnx_logits[0].argmax(-1)).sum())

    # ── Fa-zh: character times ──────────────────────────────────────────
    fa_text = " ".join(chars_onnx)
    fa_speech, fa_lengths = sound_features(fa_frontend, args.audio)
    token_ids = aligner_token_ids(aligner, args.audio, fa_text)
    token_num = len(token_ids) + 1
    fa_tokens = aligner.kwargs["tokenizer"].text2tokens(fa_text)
    if len(fa_tokens) + 1 != token_num:
        raise SystemExit(
            f"the aligner tokenises {fa_text!r} into {len(fa_tokens)} tokens, expected {token_num - 1}"
        )

    predictor = CifPredictorV3Export(fa_model.predictor).eval()
    with torch.no_grad():
        encoder_out, encoder_out_lens = fa_model.encode(fa_speech, fa_lengths)
        frame_range = torch.arange(0, int(fa_lengths.max()))
        pad = frame_range[None, :] >= fa_lengths[:, None]
        torch_alphas, torch_peaks = predictor.get_upsample_timestmap(
            encoder_out, (~pad).to(encoder_out.dtype)[:, None, :], torch.tensor([token_num])
        )
    aligner_frames = int(encoder_out_lens[0])

    fa_session = ort.InferenceSession(
        str(onnx_dir / "fa-zh-model.onnx"), options, providers=["CPUExecutionProvider"]
    )
    onnx_alphas, onnx_peaks = fa_session.run(
        ["us_alphas", "us_peaks"],
        {
            "speech": fa_speech.numpy(),
            "speech_lengths": fa_lengths.numpy().astype(np.int32),
            "token_num": np.array([token_num], dtype=np.int32),
        },
    )
    torch_fires = np.flatnonzero(torch_peaks.numpy()[0] >= 1.0 - 1e-4)
    onnx_fires = np.flatnonzero(onnx_peaks[0] >= 1.0 - 1e-4)

    ts_torch = timestamps(torch_alphas.numpy(), torch_peaks.numpy(), aligner_frames, fa_tokens)
    ts_onnx = timestamps(onnx_alphas, onnx_peaks, aligner_frames, fa_tokens)

    rows = []
    if chars_torch == chars_onnx and len(ts_torch) == len(ts_onnx) == len(chars_torch):
        for index, char in enumerate(chars_torch):
            start = abs(ts_onnx[index][0] - ts_torch[index][0])
            end = abs(ts_onnx[index][1] - ts_torch[index][1])
            rows.append(
                {
                    "index": index,
                    "char": char,
                    "torch": ts_torch[index],
                    "onnx": ts_onnx[index],
                    "start_delta_ms": start,
                    "end_delta_ms": end,
                }
            )
    worst = max((max(row["start_delta_ms"], row["end_delta_ms"]) for row in rows), default=None)
    within = bool(rows) and worst is not None and worst <= TOLERANCE_MS

    characters_agree = chars_torch == chars_onnx
    report = {
        "audio": str(args.audio),
        "audio_sha256": hashlib.sha256(args.audio.read_bytes()).hexdigest(),
        "threads": args.threads,
        "dither": 0.0,
        "characters": {
            "torch": text_torch,
            "onnx": text_onnx,
            "agree": characters_agree,
            "count": len(chars_torch),
        },
        "sensevoice": {
            "language": language,
            "text_norm": text_norm,
            "frames": frames,
            "logits": list(onnx_logits.shape),
            "max_abs_logit_delta": logit_gap,
            "argmax_mismatches": argmax_mismatches,
        },
        "timestamps": {
            "count": len(rows),
            "tolerance_ms": TOLERANCE_MS,
            "worst_delta_ms": worst,
            "within_tolerance": within,
            "per_character": rows,
        },
        "aligner_tensors": {
            "max_abs_alphas": float(np.max(np.abs(onnx_alphas - torch_alphas.numpy()))),
            "max_abs_peaks": float(np.max(np.abs(onnx_peaks - torch_peaks.numpy()))),
            "fire_positions_torch": torch_fires.tolist(),
            "fire_positions_onnx": onnx_fires.tolist(),
            "same_fire_positions": bool(np.array_equal(torch_fires, onnx_fires)),
        },
        "aligner": {
            "frames": aligner_frames,
            "token_num": token_num,
            "upsampled_frames": int(onnx_alphas.shape[1]),
        },
        "pass": bool(
            characters_agree
            and within
            and np.array_equal(torch_fires, onnx_fires)
            and argmax_mismatches == 0
        ),
    }
    text = json.dumps(report, ensure_ascii=False, indent=2) + "\n"
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(text, encoding="utf-8")
    print(text)
    return 0 if report["pass"] else 1


if __name__ == "__main__":
    sys.exit(main())
