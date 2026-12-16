"""Stage 6: subtitles (zh + bilingual srt) and optional burn-in."""
from __future__ import annotations

import pathlib

from .config import FFMPEG, ROOT
from .utils import read_json, run, wrap_zh, write_srt


def _wrap_en(text: str, width: int = 50) -> str:
    words, lines, line = text.split(), [], ""
    for w in words:
        if line and len(line) + len(w) + 1 > width:
            lines.append(line)
            line = w
        else:
            line = (line + " " + w).strip()
    if line:
        lines.append(line)
    # never drop text: fold anything beyond 2 lines into the second line
    if len(lines) > 2:
        lines = [lines[0], " ".join(lines[1:])]
    return "\n".join(lines)


def make_subtitles(workdir: pathlib.Path) -> dict:
    tr = read_json(workdir / "03_translate.json")
    segs = tr["segments"]
    zh_lines, bi_lines = [], []
    for s in segs:
        zh = "\n".join(wrap_zh(s["zh"], 28))
        zh_lines.append((s["start"], s["end"], zh))
        en_wrapped = _wrap_en(s["en"], 50)
        bi_lines.append((s["start"], s["end"], f"{en_wrapped}\n{zh}"))
    subs = workdir / "subs"
    p_zh = write_srt(subs / "zh.srt", zh_lines)
    p_bi = write_srt(subs / "bilingual.srt", bi_lines)
    return {"zh": str(p_zh), "bilingual": str(p_bi)}


def burn_subtitles(workdir: pathlib.Path, srt: pathlib.Path) -> pathlib.Path:
    """Burn subtitles into final video (re-encodes video)."""
    final = workdir / "final.mp4"
    out = workdir / "final_subbed.mp4"
    rel = srt.relative_to(workdir).as_posix()
    style = "FontName=Microsoft YaHei,FontSize=15,PrimaryColour=&H00FFFFFF,OutlineColour=&H00000000,BorderStyle=1,Outline=1.2,Shadow=0,MarginV=28"
    run([FFMPEG, "-y", "-v", "error", "-i", final, "-vf", f"subtitles={rel}:force_style='{style}'",
         "-c:v", "libx264", "-preset", "medium", "-crf", "20", "-c:a", "copy", "-movflags", "+faststart", out],
        cwd=workdir)
    return out
