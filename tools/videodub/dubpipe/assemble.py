"""Stage 5: timeline assembly, BGM preservation (Demucs), loudness, mux."""
from __future__ import annotations

import pathlib

import numpy as np
import soundfile as sf

from .config import FFMPEG, ROOT, UV
from .utils import ffprobe_duration, read_json, run, write_json

SR = 44100


def _read_mono(path, sr=SR) -> np.ndarray:
    data, fs = sf.read(str(path), dtype="float32")
    if data.ndim > 1:
        data = data.mean(axis=1)
    if fs != sr:
        n = int(round(len(data) * sr / fs))
        x_old = np.linspace(0, 1, len(data), endpoint=False)
        x_new = np.linspace(0, 1, n, endpoint=False)
        data = np.interp(x_new, x_old, data).astype("float32")
    return data


def _read_stereo(path, sr=SR) -> np.ndarray:
    data, fs = sf.read(str(path), dtype="float32")
    if data.ndim == 1:
        data = np.stack([data, data], axis=1)
    if fs != sr:
        n = int(round(len(data) * sr / fs))
        out = np.zeros((n, 2), dtype="float32")
        x_old = np.linspace(0, 1, len(data), endpoint=False)
        x_new = np.linspace(0, 1, n, endpoint=False)
        for c in range(2):
            out[:, c] = np.interp(x_new, x_old, data[:, c])
        data = out
    return data.astype("float32")


def separate_bgm(workdir: pathlib.Path, force: bool = False) -> pathlib.Path | None:
    """Vocal removal with Demucs; returns path of no_vocals.wav or None on failure."""
    out = workdir / "05_bgm.wav"
    if out.exists() and not force:
        return out
    src = workdir / "01_audio44k.wav"
    sep_dir = workdir / "demucs"
    cmd = [UV, "run", "--project", str(ROOT), "--extra", "bgm", "python", "-m", "demucs",
           "--two-stems", "vocals", "-n", "htdemucs", "--out", str(sep_dir), str(src)]
    print("[assemble] separating background music with Demucs (first run downloads ~80MB model) ...", flush=True)
    p = run(cmd, cwd=ROOT, check=False, capture=False)
    cands = [sep_dir / "htdemucs" / src.stem / "no_vocals.wav", sep_dir / "htdemucs" / "no_vocals.wav"]
    cand = next((c for c in cands if c.exists()), None)
    if p.returncode != 0 or cand is None:
        print("[assemble] WARNING: Demucs unavailable/failed; continuing without BGM", flush=True)
        return None
    cand.replace(out)
    return out


def assemble(workdir: pathlib.Path, bgm: float = 0.45, use_bgm: bool = True, force: bool = False) -> pathlib.Path:
    meta = read_json(workdir / "00_meta.json")
    index = read_json(workdir / "04_tts" / "index.json")
    if not index:
        raise RuntimeError("04_tts/index.json missing; run tts stage first")
    duration = float(meta.get("duration") or 0.0) or ffprobe_duration(workdir / meta["media"])

    # ---- dub track ----
    total = int((duration + 1.5) * SR)
    dub = np.zeros(total, dtype="float32")
    fits = pathlib.Path(workdir) / "04_tts" / "fit"
    fits.mkdir(parents=True, exist_ok=True)

    for i, seg in enumerate(index):
        if not seg.get("exists"):
            continue
        path = pathlib.Path(seg["out"])
        clip = _read_mono(path)
        if len(clip) == 0:
            continue
        start = float(seg["start"])
        next_start = float(index[i + 1]["start"]) if i + 1 < len(index) else duration
        slot = max(0.3, next_start - start)
        dur = len(clip) / SR
        if duration > 0 and start + dur > duration + 0.3:
            dur_limit = max(0.4, duration - start + 0.3)
            if dur > dur_limit:
                k = min(1.45, dur / dur_limit)
                fitted = fits / f"seg_{seg['id']:04d}.wav"
                run([FFMPEG, "-y", "-v", "error", "-i", path, "-af", f"atempo={k:.3f}", "-ar", str(SR), fitted])
                clip = _read_mono(fitted)
                dur = len(clip) / SR
        if dur > slot + 0.02:
            k = min(1.45, dur / slot)
            if k > 1.02:
                fitted = fits / f"seg_{seg['id']:04d}.wav"
                run([FFMPEG, "-y", "-v", "error", "-i", path, "-af", f"atempo={k:.3f}", "-ar", str(SR), fitted])
                clip = _read_mono(fitted)
                dur = len(clip) / SR
        # 12ms fades to avoid clicks
        f = min(int(0.012 * SR), len(clip) // 8)
        if f > 0:
            clip = clip.copy()
            clip[:f] *= np.linspace(0, 1, f, dtype="float32")
            clip[-f:] *= np.linspace(1, 0, f, dtype="float32")
        a = max(0, int(start * SR))
        b = min(total, a + len(clip))
        dub[a:b] += clip[: b - a]

    dub = dub[: int(duration * SR)] if duration > 0 else dub
    if len(dub) < total and duration <= 0:
        dub = dub[:total]

    # ---- BGM + mix ----
    bgm_path = separate_bgm(workdir) if use_bgm else None
    if bgm_path is not None:
        bg = _read_stereo(bgm_path)
        n = max(len(dub), len(bg))
        dub_pad = np.zeros(n, dtype="float32")
        dub_pad[:len(dub)] = dub
        dub_st = np.stack([dub_pad, dub_pad], axis=1)
        if len(bg) < n:
            bg = np.concatenate([bg, np.zeros((n - len(bg), 2), dtype="float32")])
        bg = bg[:n]
        # simple ducking envelope from speech activity
        env = np.abs(dub_pad)
        win = int(0.25 * SR)
        kernel = np.ones(win, dtype="float32") / win
        env = np.convolve(env, kernel, mode="same")
        gate = (env > 0.02).astype("float32")
        gate = np.convolve(gate, kernel, mode="same")
        duck = 1.0 - 0.45 * np.clip(gate, 0, 1)
        mix = dub_st + bg * (bgm * duck[:, None])
    else:
        dub_st = np.stack([dub, dub], axis=1)
        mix = dub_st

    # Voice-only track (peak-normalised for a stable silence threshold),
    # kept for optional trim analysis and for re-mixing.
    peak = float(np.max(np.abs(dub_st))) if len(dub_st) else 0.0
    voice = dub_st / peak * 0.9 if peak > 1e-6 else dub_st
    sf.write(str(workdir / "05_dub.wav"), np.clip(voice, -1, 1), SR, subtype="PCM_16")

    raw = workdir / "05_mix_raw.wav"
    sf.write(str(raw), np.clip(mix, -1, 1), SR, subtype="PCM_16")
    mix_path = workdir / "05_mix.wav"
    run([FFMPEG, "-y", "-v", "error", "-i", raw, "-af", "loudnorm=I=-16:TP=-1.5:LRA=11", "-ar", str(SR), "-ac", "2", mix_path])
    return mix_path


def mux(workdir: pathlib.Path, force: bool = False, output_name: str | None = None) -> pathlib.Path:
    meta = read_json(workdir / "00_meta.json")
    mix_path = workdir / "05_mix.wav"
    media = workdir / meta["media"]
    if meta.get("has_video"):
        out = workdir / (output_name or "final.mp4")
        if out.exists() and not force:
            return out
        run([FFMPEG, "-y", "-v", "error", "-i", media, "-i", mix_path, "-map", "0:v:0", "-map", "1:a:0",
             "-c:v", "copy", "-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart", "-shortest", out])
        return out
    out = workdir / (output_name or "final.mp3")
    if out.exists() and not force:
        return out
    run([FFMPEG, "-y", "-v", "error", "-i", mix_path, "-c:a", "libmp3lame", "-b:a", "192k", out])
    return out
