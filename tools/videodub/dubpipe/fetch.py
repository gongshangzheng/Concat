"""Stage 1: download source (yt-dlp) or accept local file; extract audio."""
from __future__ import annotations

import pathlib
import shutil
import sys

from .config import FFMPEG
from .utils import ffprobe_duration, ffprobe_has_video, read_json, run, write_json


def fetch(source: str, workdir: pathlib.Path, cookies_from_browser: str | None = None,
          max_height: int = 1080, force: bool = False) -> dict:
    """Download source video (or copy local file). Returns meta dict."""
    workdir.mkdir(parents=True, exist_ok=True)
    meta_path = workdir / "00_meta.json"
    meta = read_json(meta_path)
    if meta and (workdir / meta["media"]).exists() and not force:
        return meta

    src = pathlib.Path(source)
    if src.exists():
        dst = workdir / ("source" + src.suffix.lower())
        if not dst.exists() or force:
            shutil.copy2(src, dst)
        meta = {
            "source": str(src),
            "media": dst.name,
            "title": src.stem,
            "description": "",
            "uploader": "",
            "duration": 0.0,
            "webpage_url": "",
        }
    else:
        if not source.startswith("http"):
            raise RuntimeError(f"source not found and not a URL: {source}")
        fmt = f"bv*[height<={max_height}]+ba/b[height<={max_height}]/b"
        cmd = [
            sys.executable, "-m", "yt_dlp",
            "-f", fmt, "--merge-output-format", "mp4",
            "-o", str(workdir / "source.%(ext)s"),
            "--write-info-json", "--no-playlist", "--no-progress",
            "--retries", "5", "--fragment-retries", "5",
        ]
        # modern YouTube needs a JS runtime (deno/node/bun) to solve the player challenge
        node = shutil.which("node") or shutil.which("deno") or shutil.which("bun")
        if node:
            cmd += ["--js-runtimes", f"{pathlib.Path(node).stem}:{node}"]
        if cookies_from_browser:
            cmd += ["--cookies-from-browser", cookies_from_browser]
        cmd.append(source)
        run(cmd)
        info = read_json(workdir / "source.info.json", {}) or {}
        media = next((p for p in workdir.glob("source.*") if p.suffix.lower() in (".mp4", ".mkv", ".webm", ".mov", ".flv", ".m4v", ".mp3", ".m4a", ".wav", ".opus")), None)
        if media is None:
            raise RuntimeError("yt-dlp finished but no media file was produced (check the URL / try --cookies-from-browser)")
        meta = {
            "source": source,
            "media": media.name,
            "title": info.get("title") or media.stem,
            "description": (info.get("description") or "")[:4000],
            "uploader": info.get("uploader") or info.get("channel") or "",
            "duration": float(info.get("duration") or 0.0),
            "webpage_url": info.get("webpage_url") or source,
            "tags": info.get("tags") or [],
        }

    media = workdir / meta["media"]
    meta["has_video"] = ffprobe_has_video(media)
    meta["duration"] = meta.get("duration") or ffprobe_duration(media)
    write_json(meta_path, meta)

    # 16k mono wav for ASR / reference / emotion clips
    asr_wav = workdir / "01_audio16k.wav"
    if not asr_wav.exists() or force:
        run([FFMPEG, "-y", "-v", "error", "-i", media, "-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le", asr_wav])
    # full-quality stereo wav for background music separation
    bgm_wav = workdir / "01_audio44k.wav"
    if not bgm_wav.exists() or force:
        run([FFMPEG, "-y", "-v", "error", "-i", media, "-vn", "-ar", "44100", "-ac", "2", "-c:a", "pcm_s16le", bgm_wav])
    return meta
