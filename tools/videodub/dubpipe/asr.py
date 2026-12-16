"""Stage 2: ASR with word timestamps (faster-whisper), split into TTS-friendly segments."""
from __future__ import annotations

import pathlib
import re

from .config import MAX_SEG_CHARS, MAX_SEG_SECONDS, WHISPER_DIR, WHISPER_MODEL
from .utils import read_json, write_json

_SENT_END = re.compile(r"[.!?。！？;；:：]$")
_CLAUSE = re.compile(r"[,，、;；:：]$")


def _split_by_words(words: list, max_sec: float, max_chars: int) -> list[dict]:
    """Group word dicts into segments; break at punctuation / limits."""
    segs: list[dict] = []
    cur: list[dict] = []

    def flush(with_punct=False):
        nonlocal cur
        if cur:
            text = "".join(w["w"] for w in cur).strip()
            if text:
                segs.append({"start": cur[0]["s"], "end": cur[-1]["e"], "text": text, "words": list(cur)})
            cur = []

    for w in words:
        cur.append(w)
        dur = cur[-1]["e"] - cur[0]["s"]
        chars = sum(len(x["w"]) for x in cur)
        token = w["w"].strip()
        is_end = bool(_SENT_END.search(token))
        is_clause = bool(_CLAUSE.search(token))
        # break at sentence end if we already have something, or when limits exceeded
        if is_end and (dur >= 1.2 or chars >= 25):
            flush()
        elif dur > max_sec:
            # too long: prefer breaking before the last word if it was a clause boundary
            if len(cur) > 3:
                last = cur.pop()
                flush()
                cur = [last]
            else:
                flush()
        elif chars > max_chars:
            flush()
        elif is_clause and dur > max_sec * 0.65 and len(cur) > 3:
            flush()
    flush()
    return segs


def _register_nvidia_dlls():
    """Make CUDA 12 runtime DLLs (from torch cu128 wheels) visible to ctranslate2 on Windows."""
    import os
    import pathlib
    import site

    from .config import INDEXTTS_DIR

    site_dirs = list(site.getsitepackages())
    try:
        site_dirs.append(site.getusersitepackages())
    except Exception:
        pass
    # torch wheel for cu128 ships cublas/cudnn/cudart DLLs in torch/lib
    site_dirs.append(str(INDEXTTS_DIR / ".venv" / "Lib" / "site-packages"))
    for sp in site_dirs:
        sp = pathlib.Path(sp)
        cands = [sp / "torch" / "lib"]
        nv = sp / "nvidia"
        if nv.is_dir():
            cands += [sub / "bin" for sub in nv.iterdir() if (sub / "bin").is_dir()]
        for cand in cands:
            if not cand.is_dir():
                continue
            try:
                os.add_dll_directory(str(cand))
            except Exception:
                pass
            os.environ["PATH"] = str(cand) + os.pathsep + os.environ.get("PATH", "")


def transcribe(workdir: pathlib.Path, language: str | None = None, model_name: str = WHISPER_MODEL,
               force: bool = False) -> dict:
    out_path = workdir / "02_asr.json"
    cached = read_json(out_path)
    if cached and not force:
        return cached

    import os

    _register_nvidia_dlls()
    import numpy as np
    import soundfile as sf
    from faster_whisper import WhisperModel

    wav = workdir / "01_audio16k.wav"
    WHISPER_DIR.mkdir(parents=True, exist_ok=True)
    device = os.environ.get("VDUB_ASR_DEVICE", "cuda")
    compute_type = os.environ.get("VDUB_ASR_COMPUTE", "float16" if device == "cuda" else "int8_float32")
    model = WhisperModel(model_name, device=device, compute_type=compute_type, download_root=str(WHISPER_DIR))
    # decode the wav ourselves (soundfile) and pass a float32 mono 16k array;
    # faster-whisper's own PyAV decode path is incompatible with the av wheel we get.
    audio, sr = sf.read(str(wav), dtype="float32")
    if audio.ndim > 1:
        audio = audio.mean(axis=1)
    if sr != 16000:
        n = int(round(len(audio) * 16000 / sr))
        audio = np.interp(np.linspace(0, 1, n, endpoint=False), np.linspace(0, 1, len(audio), endpoint=False), audio).astype("float32")
    segments, info = model.transcribe(
        audio,
        language=language,
        beam_size=5,
        vad_filter=True,
        vad_parameters=dict(min_silence_duration_ms=300),
        condition_on_previous_text=True,
        word_timestamps=True,
    )

    all_words = []
    for seg in segments:
        words = []
        if seg.words:
            for w in seg.words:
                words.append({"s": float(w.start), "e": float(w.end), "w": w.word})
        else:
            # very short segment without word timing -> split evenly by chars
            txt = seg.text
            n = max(len(txt), 1)
            for i, ch in enumerate(txt):
                words.append({"s": seg.start + (seg.end - seg.start) * i / n,
                              "e": seg.start + (seg.end - seg.start) * (i + 1) / n, "w": ch})
        all_words.extend(words)

    raw_segs = _split_by_words(all_words, MAX_SEG_SECONDS, MAX_SEG_CHARS)
    # clean up: strip leading spaces, drop empties, ensure monotonic and non-overlapping
    result = []
    prev_end = 0.0
    for i, s in enumerate(raw_segs):
        text = re.sub(r"\s+", " ", s["text"]).strip()
        if not text or not re.search(r"[A-Za-z0-9\u4e00-\u9fff]", text):
            continue
        start = max(s["start"], prev_end)
        end = max(s["end"], start + 0.25)
        words_out = [
            {"s": round(float(w["s"]), 3), "e": round(float(w["e"]), 3), "w": w["w"]}
            for w in s.get("words", [])
        ]
        result.append({"id": len(result), "start": round(start, 3), "end": round(end, 3), "text": text,
                       "words": words_out})
        prev_end = end

    data = {
        "language": info.language if hasattr(info, "language") else language,
        "duration": getattr(info, "duration", 0.0),
        "model": model_name,
        "segments": result,
    }
    write_json(out_path, data)
    return data
