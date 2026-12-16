"""Small helpers: subprocess, ffprobe, json, srt time."""
from __future__ import annotations

import json
import os
import pathlib
import re
import subprocess
import unicodedata
from typing import Iterable

from .config import FFMPEG, FFPROBE

_PRONUNCIATION_ANNOTATION = re.compile(r"<([^|>\n]+)\|([^>\n]+)>")


def strip_pronunciation_annotations(text: str) -> str:
    """Drop IndexTTS ``<word|reading>`` markup for display text (subtitles)."""
    return _PRONUNCIATION_ANNOTATION.sub(r"\1", str(text))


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


def wrap_zh(text: str, width: int = 28) -> list[str]:
    """Wrap a Chinese line for subtitles; prefers punctuation breaks, never starts a line with punctuation."""
    text = text.strip()
    if len(text) <= width:
        return [text]
    parts, cur = [], ""
    punct = "，,。；;、！!？?：: "
    for ch in text:
        cur += ch
        if len(cur) >= width or (ch in punct and len(cur) >= width * 0.8):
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


# Width of one full-width CJK character in half-width units used for
# burned single-line cues.
SINGLE_LINE_WIDTH = 64
_ASCII_WORD = re.compile(r"[A-Za-z0-9]+(?:[.,:/_-][A-Za-z0-9]+)*")
_BREAK_PUNCT = "，,。；;、！!？?：: "
_LEADING_PUNCT = "，,。；;、！!？?：:）)」』》”’"


def char_width(ch: str) -> int:
    """Display width of one character in half-width units (CJK is 2)."""
    return 2 if unicodedata.east_asian_width(ch) in ("W", "F", "A") else 1


def display_width(text: str) -> int:
    """Display width of mixed CJK/Latin text in half-width units."""
    return sum(char_width(ch) for ch in text)


def _atoms(text: str) -> list[str]:
    atoms: list[str] = []
    index = 0
    while index < len(text):
        ch = text[index]
        if ch == " ":
            if atoms and atoms[-1] != " ":
                atoms.append(ch)
            index += 1
            continue
        match = _ASCII_WORD.match(text, index)
        if match:
            atoms.append(match.group(0))
            index = match.end()
            continue
        atoms.append(ch)
        index += 1
    return atoms


def _hard_split(atom: str, max_width: int) -> list[str]:
    parts, cur, width = [], "", 0
    for ch in atom:
        w = char_width(ch)
        if cur and width + w > max_width:
            parts.append(cur)
            cur, width = "", 0
        cur += ch
        width += w
    if cur:
        parts.append(cur)
    return parts


def split_single_line(text: str, max_width: int = SINGLE_LINE_WIDTH) -> list[str]:
    """Split Chinese subtitle text into one-line cues no wider than ``max_width``
    half-width units. Breaks prefer spaces and punctuation; punctuation never
    starts a cue and no characters are dropped."""
    text = " ".join(str(text).split())
    if not text:
        return []
    atoms: list[str] = []
    for atom in _atoms(text):
        if display_width(atom) > max_width:
            atoms.extend(_hard_split(atom, max_width))
        else:
            atoms.append(atom)
    n = len(atoms)
    inf = float("inf")
    # Dynamic programming: fewest cues, then natural breaks near a comfortable
    # fill width. Every candidate range keeps its text on one line.
    best: list[tuple[int, float]] = [(10**9, inf)] * (n + 1)
    prev = [-1] * (n + 1)
    best[0] = (0, 0.0)
    for end in range(1, n + 1):
        for start in range(end - 1, -1, -1):
            if best[start][0] > 10**8:
                continue
            raw = "".join(atoms[start:end])
            chunk = " ".join(raw.split())
            if not chunk:
                continue
            width = display_width(chunk)
            if width > max_width:
                continue
            if chunk[0] in _LEADING_PUNCT:
                continue
            last = atoms[end - 1]
            natural = (
                end == n
                or last == " "
                or last[-1:] in _BREAK_PUNCT
            )
            penalty = 0.0 if natural else 500.0
            balance = abs(width - max_width * 0.72)
            candidate = (best[start][0] + 1, best[start][1] + penalty + balance)
            if candidate < best[end]:
                best[end] = candidate
                prev[end] = start
    chunks: list[str] = []
    end = n
    while end > 0:
        start = prev[end]
        if start < 0:
            # Fallback for unbreakable input: emit the rest as one cue.
            chunks.append(" ".join(text.split()))
            break
        chunks.append(" ".join("".join(atoms[start:end]).split()))
        end = start
    chunks.reverse()
    # Safety net: never leave a leading punctuation mark on a cue.
    fixed: list[str] = []
    for chunk in chunks:
        if fixed and chunk and chunk[0] in _LEADING_PUNCT:
            mark = chunk[0]
            rest = chunk[1:].lstrip()
            fixed[-1] += mark
            if rest:
                fixed.append(rest)
        else:
            fixed.append(chunk)
    return fixed
