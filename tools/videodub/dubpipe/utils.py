"""Small helpers: subprocess, ffprobe, json, srt time."""
from __future__ import annotations

import json
import os
import pathlib
import subprocess
from typing import Iterable

from .config import FFMPEG, FFPROBE


def run(cmd: list, cwd=None, env: dict | None = None, check: bool = True, capture: bool = True):
    e = dict(os.environ)
    e.setdefault("PYTHONUTF8", "1")
    e.setdefault("PYTHONIOENCODING", "utf-8")
    if env:
        e.update(env)
    p = subprocess.run(
        [str(c) for c in cmd],
        cwd=str(cwd) if cwd else None,
        env=e,
        capture_output=capture,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if check and p.returncode != 0:
        tail = ""
        if capture:
            tail = (p.stdout or "")[-1500:] + "\n" + (p.stderr or "")[-3000:]
        raise RuntimeError(f"command failed ({p.returncode}): {' '.join(str(c) for c in cmd)}\n{tail}")
    return p


def ffprobe_duration(path) -> float:
    p = run([FFPROBE, "-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", path])
    try:
        return float(p.stdout.strip())
    except ValueError:
        return 0.0


def ffprobe_has_video(path) -> bool:
    p = run([FFPROBE, "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name", "-of", "csv=p=0", path])
    return bool(p.stdout.strip())


def read_json(path, default=None):
    path = pathlib.Path(path)
    if not path.exists():
        return default
    return json.loads(path.read_text(encoding="utf-8"))


def write_json(path, data):
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8")


def srt_time(t: float) -> str:
    if t < 0:
        t = 0.0
    ms = int(round(t * 1000))
    h, ms = divmod(ms, 3600000)
    m, ms = divmod(ms, 60000)
    s, ms = divmod(ms, 1000)
    return f"{h:02d}:{m:02d}:{s:02d},{ms:03d}"


def write_srt(path, lines: Iterable[tuple[float, float, str]]):
    """lines: (start, end, text) where text may contain '\\n'."""
    path = pathlib.Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    out = []
    for i, (start, end, text) in enumerate(lines, 1):
        out.append(f"{i}\n{srt_time(start)} --> {srt_time(end)}\n{text}\n")
    path.write_text("\n".join(out), encoding="utf-8")
    return path


def wrap_zh(text: str, width: int = 16) -> list[str]:
    """Wrap a Chinese line for subtitles; prefers punctuation breaks, never starts a line with punctuation."""
    text = text.strip()
    if len(text) <= width:
        return [text]
    parts, cur = [], ""
    punct = "，,。；;、！!？?：: "
    for ch in text:
        cur += ch
        if len(cur) >= width or (ch in punct and len(cur) >= width * 0.6):
            parts.append(cur.strip())
            cur = ""
    if cur.strip():
        parts.append(cur.strip())
    # don't let a line start with punctuation: pull it back onto the previous line
    lead = "，,。；;、！!？?：:）)」』》”’"
    fixed = []
    for p in parts:
        if fixed and p and p[0] in lead:
            fixed[-1] += p[0]
            p = p[1:].lstrip()
        if p:
            fixed.append(p)
    return fixed
