"""Stage 6: subtitles (zh + bilingual srt + single-line burn cues) and burn-in."""
from __future__ import annotations

import pathlib
import re

from .config import FFMPEG, FFPROBE, SUBTITLE_LAYOUTS
from .utils import (
    SINGLE_LINE_WIDTH,
    display_width,
    read_json,
    run,
    split_single_line,
    strip_pronunciation_annotations,
    write_srt,
    wrap_zh,
)

_TIME = re.compile(
    r"(\d{1,2}):(\d{2}):(\d{2})[,.](\d{3})\s*-->\s*(\d{1,2}):(\d{2}):(\d{2})[,.](\d{3})"
)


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


def _seconds(groups: tuple[str, ...]) -> float:
    h, m, s, ms = (int(part) for part in groups)
    return h * 3600 + m * 60 + s + ms / 1000.0


def _parse_srt(text: str) -> list[dict]:
    cues: list[dict] = []
    for block in re.split(r"\n\s*\n", text.replace("\r\n", "\n").strip()):
        lines = block.splitlines()
        for index, line in enumerate(lines):
            match = _TIME.search(line)
            if match is None:
                continue
            body = " ".join(" ".join(lines[index + 1 :]).split())
            if body:
                cues.append(
                    {
                        "start": _seconds(match.groups()[:4]),
                        "end": _seconds(match.groups()[4:]),
                        "text": body,
                    }
                )
            break
    return cues


def _single_line_cues(segs: list[dict], max_width: int = SINGLE_LINE_WIDTH) -> list[tuple[float, float, str]]:
    """One-line burn cues; a translated segment too wide for one line is split
    into sequential cues with duration shared by display width."""
    out: list[tuple[float, float, str]] = []
    for seg in segs:
        start = float(seg["start"])
        end = float(seg["end"])
        chunks = split_single_line(strip_pronunciation_annotations(seg.get("zh") or ""), max_width)
        if not chunks:
            continue
        if len(chunks) == 1:
            out.append((start, end, chunks[0]))
            continue
        weights = [max(1, display_width(chunk)) for chunk in chunks]
        total = float(sum(weights))
        span = max(0.0, end - start)
        acc = 0
        cursor = start
        for index, (chunk, weight) in enumerate(zip(chunks, weights)):
            acc += weight
            cue_end = end if index == len(chunks) - 1 else round(start + span * acc / total, 3)
            out.append((cursor, cue_end, chunk))
            cursor = cue_end
    return out


def make_subtitles(workdir: pathlib.Path) -> dict:
    tr = read_json(workdir / "03_translate.json")
    segs = tr["segments"]
    zh_lines, bi_lines = [], []
    for s in segs:
        display_zh = strip_pronunciation_annotations(s["zh"])
        zh = "\n".join(wrap_zh(display_zh, 28))
        zh_lines.append((s["start"], s["end"], zh))
        en_wrapped = _wrap_en(s["en"], 50)
        bi_lines.append((s["start"], s["end"], f"{en_wrapped}\n{zh}"))
    single_lines = _single_line_cues(segs)
    subs = workdir / "subs"
    p_zh = write_srt(subs / "zh.srt", zh_lines)
    p_bi = write_srt(subs / "bilingual.srt", bi_lines)
    p_single = write_srt(subs / "zh.single.srt", single_lines)
    return {"zh": str(p_zh), "bilingual": str(p_bi), "single": str(p_single)}


def _video_size(path: pathlib.Path) -> tuple[int, int]:
    proc = run(
        [
            FFPROBE,
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0:s=x",
            str(path),
        ]
    )
    for line in (proc.stdout or "").splitlines():
        parts = line.strip().split("x")
        if len(parts) >= 2 and parts[0].isdigit() and parts[1].isdigit():
            return int(parts[0]), int(parts[1])
    raise RuntimeError(f"could not read video dimensions of {path}")


def bar_geometry(width: int, height: int) -> dict:
    """Layout numbers for the bottom-black-bar subtitle mode."""
    font_px = max(12, round(height * 15.0 / 288.0))
    bar_h = max(round(height * 0.14), round(font_px * 2.1))
    if bar_h % 2:
        bar_h += 1
    out_h = height + bar_h
    margin_v = max(4, round((bar_h - font_px * 1.2) / 2))
    margin_lr = max(8, round(width * 0.04))
    outline = round(font_px * 1.2 / 15.0, 1)
    return {
        "width": int(width),
        "height": int(height),
        "font_px": int(font_px),
        "bar_h": int(bar_h),
        "out_h": int(out_h),
        "margin_v": int(margin_v),
        "margin_lr": int(margin_lr),
        "outline": outline,
    }


def _ass_time(t: float) -> str:
    cs = int(round(max(0.0, t) * 100))
    h, cs = divmod(cs, 360000)
    m, cs = divmod(cs, 6000)
    s, cs = divmod(cs, 100)
    return f"{h}:{m:02d}:{s:02d}.{cs:02d}"


def _ass_text(text: str) -> str:
    return (
        " ".join(text.replace("{", "｛").replace("}", "｝").split())
    )


def build_bar_ass(cues: list[dict], geo: dict) -> str:
    """ASS document placing one-line cues centered in the bottom black bar."""
    lines = [
        "[Script Info]",
        "ScriptType: v4.00+",
        f"PlayResX: {geo['width']}",
        f"PlayResY: {geo['out_h']}",
        "WrapStyle: 2",
        "ScaledBorderAndShadow: yes",
        "YCbCr Matrix: TV.709",
        "",
        "[V4+ Styles]",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding",
        (
            f"Style: Default,Microsoft YaHei,{geo['font_px']},&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,"
            f"0,0,0,0,100,100,0,0,1,{geo['outline']},0,2,{geo['margin_lr']},{geo['margin_lr']},{geo['margin_v']},1"
        ),
        "",
        "[Events]",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text",
    ]
    for cue in cues:
        lines.append(
            f"Dialogue: 0,{_ass_time(cue['start'])},{_ass_time(cue['end'])},Default,,0,0,0,,{_ass_text(cue['text'])}"
        )
    return "\n".join(lines) + "\n"


def burn_subtitles(workdir: pathlib.Path, srt: pathlib.Path, *, layout: str = "overlay") -> pathlib.Path:
    """Burn subtitles into final video (re-encodes video).

    ``overlay`` keeps the original on-picture subtitles; ``bar`` pads a black
    bar below the picture and draws the same one-line cues inside it.
    """
    if layout not in SUBTITLE_LAYOUTS:
        raise ValueError(f"invalid subtitle layout {layout!r}; valid layouts: {', '.join(SUBTITLE_LAYOUTS)}")
    workdir = pathlib.Path(workdir)
    final = workdir / "final.mp4"
    out = workdir / "final_subbed.mp4"
    srt = pathlib.Path(srt)
    rel = srt.relative_to(workdir).as_posix()

    if layout == "overlay":
        style = "FontName=Microsoft YaHei,FontSize=15,PrimaryColour=&H00FFFFFF,OutlineColour=&H00000000,BorderStyle=1,Outline=1.2,Shadow=0,MarginV=28"
        run(
            [
                FFMPEG,
                "-y",
                "-v",
                "error",
                "-i",
                str(final),
                "-vf",
                f"subtitles={rel}:force_style='{style}'",
                "-c:v",
                "libx264",
                "-preset",
                "medium",
                "-crf",
                "20",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "copy",
                "-movflags",
                "+faststart",
                str(out),
            ],
            cwd=workdir,
        )
        return out

    if not final.is_file():
        raise RuntimeError("burn layout bar requires final.mp4")
    width, height = _video_size(final)
    geo = bar_geometry(width, height)
    cues = _parse_srt(srt.read_text(encoding="utf-8"))
    ass_path = workdir / "subs" / "zh.bar.ass"
    ass_path.parent.mkdir(parents=True, exist_ok=True)
    ass_path.write_text(build_bar_ass(cues, geo), encoding="utf-8")
    rel_ass = ass_path.relative_to(workdir).as_posix()
    vf = f"pad=iw:ih+{geo['bar_h']}:0:0:black,ass={rel_ass}"
    run(
        [
            FFMPEG,
            "-y",
            "-v",
            "error",
            "-i",
            str(final),
            "-vf",
            vf,
            "-c:v",
            "libx264",
            "-preset",
            "medium",
            "-crf",
            "20",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "copy",
            "-movflags",
            "+faststart",
            str(out),
        ],
        cwd=workdir,
    )
    return out
