"""Optional long-silence trimming: cut gaps in the voice track, keep margins,
re-encode the final media and remap the SubRip files."""
from __future__ import annotations

import pathlib
import re
import shutil
import wave

import numpy as np

from .config import FFMPEG
from .utils import ffprobe_duration, read_json, run, write_json, write_srt

_TIME = re.compile(
    r"(\d{1,2}):(\d{2}):(\d{2})[,.](\d{3})\s*-->\s*(\d{1,2}):(\d{2}):(\d{2})[,.](\d{3})"
)


def _stamp(groups: tuple[str, ...]) -> float:
    h, m, s, ms = (int(part) for part in groups)
    return h * 3600 + m * 60 + s + ms / 1000.0


def parse_srt(text: str) -> list[dict]:
    """Parse SubRip text into `{start, end, text}` cues (timestamps in seconds)."""
    cues: list[dict] = []
    block: list[str] = []

    def flush() -> None:
        for index, line in enumerate(block):
            match = _TIME.search(line)
            if match is None:
                continue
            body = "\n".join(block[index + 1 :]).strip()
            if body:
                cues.append(
                    {
                        "start": _stamp(match.groups()[:4]),
                        "end": _stamp(match.groups()[4:]),
                        "text": body,
                    }
                )
            return

    for raw in text.replace("\r\n", "\n").replace("\r", "\n").split("\n"):
        if raw.strip() == "":
            if block:
                flush()
                block = []
        else:
            block.append(raw)
    if block:
        flush()
    return cues


def remap_time(t: float, removals: list[dict]) -> float:
    """Move `t` on the trimmed timeline, collapsing removed stretches."""
    shift = 0.0
    for removal in removals:
        start = float(removal["start"])
        end = float(removal["end"])
        if end <= start:
            continue
        if t >= end:
            shift += end - start
        elif t > start:
            shift += t - start
            break
        else:
            break
    return max(0.0, t - shift)


def remap_srt(path: pathlib.Path, removals: list[dict], duration: float) -> int:
    """Rewrite a SubRip file against the cut timeline; returns cues kept."""
    cues = parse_srt(path.read_text(encoding="utf-8"))
    lines: list[tuple[float, float, str]] = []
    for cue in cues:
        start = remap_time(cue["start"], removals)
        end = min(duration, remap_time(cue["end"], removals))
        if end - start >= 0.05:
            lines.append((start, end, cue["text"]))
    write_srt(path, lines)
    return len(lines)


def detect_silences(
    voice_path: pathlib.Path,
    duration: float,
    *,
    noise_db: float = -40.0,
    min_silence: float = 1.0,
    margin: float = 0.15,
    window: float = 0.02,
) -> list[dict]:
    """Find internal silences in a 16-bit PCM voice-only WAV and return the
    ranges to remove, inset by `margin` on both sides. Leading and trailing
    silence are left alone so intro/outro music survives."""
    with wave.open(str(voice_path), "rb") as wav:
        channels = wav.getnchannels()
        width = wav.getsampwidth()
        rate = wav.getframerate()
        frames = wav.getnframes()
        raw = wav.readframes(frames)
    if width != 2:
        raise RuntimeError(f"trim expects 16-bit PCM wav, got {width * 8}-bit")
    data = np.frombuffer(raw, dtype="<i2").astype(np.float32) / 32768.0
    if channels > 1:
        data = data.reshape(-1, channels).mean(axis=1)
    win = max(1, int(round(rate * window)))
    count = len(data) // win
    if count == 0:
        return []
    rms = np.sqrt(np.mean(data[: count * win].reshape(count, win) ** 2, axis=1))
    silent = rms < 10.0 ** (noise_db / 20.0)
    step = win / rate
    limit = duration if duration > 0 else len(data) / rate
    limit = min(limit, len(data) / rate)

    removals: list[dict] = []
    voice_before = False
    index = 0
    while index < count:
        if not silent[index]:
            voice_before = True
            index += 1
            continue
        end = index
        while end < count and silent[end]:
            end += 1
        # Only gaps between two spoken stretches; leading/trailing silence
        # may carry music and is not a pause to cut.
        if voice_before and end < count:
            start_s = index * step
            end_s = end * step
            if end_s - start_s >= min_silence:
                cut_start = max(0.0, start_s + margin)
                cut_end = min(limit, end_s - margin)
                if cut_end - cut_start >= 0.05:
                    removals.append(
                        {"start": round(cut_start, 3), "end": round(cut_end, 3)}
                    )
        index = end
    return removals


def _keeps(removals: list[dict], duration: float) -> list[tuple[float, float]]:
    keeps: list[tuple[float, float]] = []
    cursor = 0.0
    for removal in sorted(removals, key=lambda item: item["start"]):
        start = max(cursor, float(removal["start"]))
        end = min(duration, float(removal["end"]))
        if end <= start:
            continue
        if start - cursor > 0.02:
            keeps.append((cursor, start))
        cursor = max(cursor, end)
    if duration - cursor > 0.02:
        keeps.append((cursor, duration))
    return keeps or [(0.0, duration)]


def build_filter(
    keeps: list[tuple[float, float]], has_video: bool
) -> str:
    """The ffmpeg filter graph cutting `keeps` out of input 0 in order."""
    parts: list[str] = []
    inputs: list[str] = []
    for index, (start, end) in enumerate(keeps):
        if has_video:
            parts.append(
                f"[0:v]trim=start={start:.3f}:end={end:.3f},setpts=PTS-STARTPTS[v{index}]"
            )
        parts.append(
            f"[0:a]atrim=start={start:.3f}:end={end:.3f},asetpts=PTS-STARTPTS[a{index}]"
        )
        inputs.append((f"[v{index}]" if has_video else "") + f"[a{index}]")
    if has_video:
        parts.append(
            "".join(inputs) + f"concat=n={len(keeps)}:v=1:a=1[vout][aout]"
        )
    else:
        parts.append("".join(inputs) + f"concat=n={len(keeps)}:v=0:a=1[aout]")
    return ";\n".join(parts)


def cut_media(
    raw: pathlib.Path,
    out: pathlib.Path,
    removals: list[dict],
    duration: float,
    has_video: bool,
) -> None:
    """Cut `removals` out of `raw` into `out`, keeping video and audio aligned."""
    keeps = _keeps(removals, duration)
    script = out.parent / "07_trim.filter"
    script.write_text(build_filter(keeps, has_video), encoding="utf-8")
    if has_video:
        cmd = [
            FFMPEG, "-y", "-v", "error", "-i", str(raw),
            "-/filter_complex", str(script),
            "-map", "[vout]", "-map", "[aout]",
            "-c:v", "libx264", "-preset", "medium", "-crf", "20",
            "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "192k",
            "-movflags", "+faststart", str(out),
        ]
    else:
        cmd = [
            FFMPEG, "-y", "-v", "error", "-i", str(raw),
            "-/filter_complex", str(script),
            "-map", "[aout]", "-c:a", "libmp3lame", "-b:a", "192k", str(out),
        ]
    try:
        run(cmd)
    finally:
        script.unlink(missing_ok=True)


def trim_media(
    workdir: pathlib.Path,
    meta: dict | None = None,
    *,
    silence_db: float = -40.0,
    min_silence: float = 1.0,
    margin: float = 0.15,
    force: bool = False,
) -> tuple[pathlib.Path, dict]:
    """Trim internal long silences from the raw assembled media and remap the
    subtitles. Returns `(final_path, info)`; `info` is also written to
    `07_trim.json` and reused when the settings match."""
    workdir = pathlib.Path(workdir)
    meta = meta or read_json(workdir / "00_meta.json", {}) or {}
    has_video = bool(meta.get("has_video"))
    raw = workdir / ("final_raw.mp4" if has_video else "final_raw.mp3")
    out = workdir / ("final.mp4" if has_video else "final.mp3")
    if not raw.is_file():
        raise RuntimeError(f"trim requires {raw.name}; run assemble first")
    voice = workdir / "05_dub.wav"
    if not voice.is_file():
        raise RuntimeError("trim requires 05_dub.wav; run assemble first")
    duration = ffprobe_duration(raw) or float(meta.get("duration") or 0.0)
    if duration <= 0:
        raise RuntimeError("trim could not determine the final media duration")

    info_path = workdir / "07_trim.json"
    cached = read_json(info_path)
    same = (
        isinstance(cached, dict)
        and cached.get("version") == 1
        and cached.get("silence_db") == float(silence_db)
        and cached.get("silence_min") == float(min_silence)
        and cached.get("margin") == float(margin)
    )
    if same and out.is_file() and not force:
        removals = list(cached.get("removals") or [])
        new_duration = float(cached.get("duration") or duration)
        info = cached
    else:
        removals = detect_silences(
            voice,
            duration,
            noise_db=float(silence_db),
            min_silence=float(min_silence),
            margin=float(margin),
        )
        if removals:
            cut_media(raw, out, removals, duration, has_video)
            new_duration = round(
                max(0.0, duration - sum(r["end"] - r["start"] for r in removals)),
                3,
            )
        else:
            if out.exists():
                out.unlink()
            shutil.copy2(raw, out)
            new_duration = round(duration, 3)
        info = {
            "version": 1,
            "silence_db": float(silence_db),
            "silence_min": float(min_silence),
            "margin": float(margin),
            "original_duration": round(duration, 3),
            "duration": new_duration,
            "removed_seconds": round(max(0.0, duration - new_duration), 3),
            "removals": removals,
        }
        write_json(info_path, info)

    if removals:
        for name in ("zh.srt", "bilingual.srt", "zh.single.srt"):
            path = workdir / "subs" / name
            if path.is_file():
                remap_srt(path, removals, new_duration)
    return out, info
