"""Offline multi-ratio themed cover renderer (Pillow + numpy only).

Public interface follows ``openspec/changes/add-dub-toolchain/design.org`` D2:
``COVER_RATIOS``, ``COVER_THEMES``, ``select_cover_frame``, ``render_cover`` and
``render_covers``. No network access, no GPU, no model loading.
"""
from __future__ import annotations

import glob
import re
import shutil
import subprocess
import tempfile
from functools import lru_cache
from pathlib import Path
from typing import Sequence

import numpy as np
from PIL import Image, ImageColor, ImageDraw, ImageFont

COVER_RATIOS: dict[str, tuple[int, int]] = {
    "4:3": (1200, 900),
    "3:4": (1200, 1600),
    "16:9": (1920, 1080),
    "9:16": (1080, 1920),
}

COVER_THEMES: tuple[str, ...] = (
    "editorial-dark",
    "clean-light",
    "tech-grid",
    "warm-card",
)

_FONT_CANDIDATES = (
    r"C:\Windows\Fonts\msyhbd.ttc",
    r"C:\Windows\Fonts\msyh.ttc",
    "/System/Library/Fonts/PingFang.ttc",
)

_THEME_STYLES: dict[str, dict[str, object]] = {
    "editorial-dark": {
        "text": (255, 255, 255),
        "muted": (226, 219, 203),
        "accent": (245, 185, 66),
        "panel": (10, 10, 12),
        "border": (72, 64, 52),
    },
    "clean-light": {
        "text": (24, 26, 30),
        "muted": (79, 85, 96),
        "accent": (37, 99, 235),
        "panel": (246, 244, 239),
        "border": (196, 190, 180),
    },
    "tech-grid": {
        "text": (240, 248, 255),
        "muted": (178, 203, 220),
        "accent": (34, 211, 238),
        "panel": (8, 14, 22),
        "border": (40, 78, 96),
    },
    "warm-card": {
        "text": (74, 46, 31),
        "muted": (112, 82, 61),
        "accent": (176, 112, 60),
        "panel": (243, 232, 216),
        "border": (118, 78, 52),
    },
}


# ---------------------------------------------------------------------------
# Frame selection
# ---------------------------------------------------------------------------


def _extract_frame(video: str, t: float, out: str, ffmpeg: str = "ffmpeg") -> Path:
    """Extract one PNG frame at time ``t`` seconds with ffmpeg."""
    out_path = Path(out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    cmd = [
        ffmpeg,
        "-y",
        "-ss",
        f"{float(t):.3f}",
        "-i",
        str(video),
        "-frames:v",
        "1",
        str(out_path),
    ]
    proc = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if proc.returncode != 0 or not out_path.is_file():
        raise RuntimeError(f"ffmpeg failed to extract frame at {float(t):.3f}s from {video}")
    return out_path


def _frame_stats(path: str | Path) -> tuple[float, float]:
    """Return ``(mean_luminance, sharpness)`` for an image.

    Luminance is the grayscale mean; sharpness is the mean absolute difference
    between neighbouring grayscale pixels (both axes averaged).
    """
    with Image.open(path) as img:
        gray = np.asarray(img.convert("L"), dtype=np.float32)
    if gray.size == 0:
        return 0.0, 0.0
    luminance = float(gray.mean())
    dx = float(np.abs(np.diff(gray, axis=1)).mean()) if gray.shape[1] > 1 else 0.0
    dy = float(np.abs(np.diff(gray, axis=0)).mean()) if gray.shape[0] > 1 else 0.0
    if gray.shape[0] <= 1:
        sharpness = dx
    elif gray.shape[1] <= 1:
        sharpness = dy
    else:
        sharpness = (dx + dy) / 2.0
    return luminance, sharpness


def select_cover_frame(
    video_path,
    duration,
    *,
    sample_fractions: Sequence[float] = (0.12, 0.28, 0.45, 0.65, 0.82),
    workdir=None,
    ffmpeg: str = "ffmpeg",
) -> tuple[Path, dict]:
    """Pick a cover frame from ``video_path``.

    Candidate frames are extracted at ``fraction * duration`` and scored with
    Pillow/numpy. Frames that are black (luminance < 16) or blurry (sharpness
    below ``max(median * 0.6, 2.0)``) are skipped; the first passing frame is
    used. If no candidate passes, the sharpest one is returned as a fallback so
    a noisy input cannot silently drop the cover.
    """
    tmpdir = Path(tempfile.mkdtemp(prefix="videodub-cover-"))
    candidates: list[dict] = []
    try:
        for idx, fraction in enumerate(sample_fractions):
            t = max(0.0, float(duration) * float(fraction))
            out = tmpdir / f"cand_{idx:02d}.png"
            try:
                if ffmpeg == "ffmpeg":
                    produced = _extract_frame(str(video_path), t, str(out))
                else:
                    produced = _extract_frame(str(video_path), t, str(out), ffmpeg=ffmpeg)
                frame_file = Path(produced) if produced else out
            except Exception:
                continue
            if not frame_file.is_file():
                continue
            try:
                luminance, sharpness = _frame_stats(frame_file)
            except Exception:
                continue
            candidates.append(
                {
                    "path": frame_file,
                    "frame_time": float(t),
                    "luminance": luminance,
                    "sharpness": sharpness,
                }
            )

        if not candidates:
            raise RuntimeError(f"no candidate cover frames could be extracted from {video_path}")

        median_sharpness = float(np.median([c["sharpness"] for c in candidates]))
        threshold = max(median_sharpness * 0.6, 2.0)

        chosen = None
        for cand in candidates:
            if cand["luminance"] >= 16.0 and cand["sharpness"] >= threshold:
                chosen = cand
                break
        if chosen is None:
            chosen = max(candidates, key=lambda c: c["sharpness"])

        meta = {
            "frame_time": float(chosen["frame_time"]),
            "luminance": float(chosen["luminance"]),
            "sharpness": float(chosen["sharpness"]),
        }

        if workdir is not None:
            wd = Path(workdir)
            wd.mkdir(parents=True, exist_ok=True)
            dest = wd / "cover_frame.png"
            try:
                with Image.open(chosen["path"]) as img:
                    img.save(dest, format="PNG")
            except Exception:
                shutil.copyfile(chosen["path"], dest)

        return Path(chosen["path"]), meta
    except Exception:
        shutil.rmtree(tmpdir, ignore_errors=True)
        raise


# ---------------------------------------------------------------------------
# Fonts and text layout
# ---------------------------------------------------------------------------


@lru_cache(maxsize=1)
def _font_path() -> str | None:
    for cand in _FONT_CANDIDATES:
        if Path(cand).is_file():
            return str(cand)
    patterns = (
        "/usr/share/fonts/**/NotoSansCJK*",
        "/usr/share/fonts/**/NotoSansCJK*.ttc",
        "/usr/share/fonts/**/NotoSansCJK*.otf",
    )
    for pattern in patterns:
        try:
            matches = sorted(glob.glob(pattern, recursive=True))
        except Exception:
            matches = []
        for match in matches:
            if Path(match).is_file():
                return match
    return None


@lru_cache(maxsize=128)
def _load_font(size: int):
    size = max(8, int(size))
    path = _font_path()
    if path:
        try:
            return ImageFont.truetype(path, size)
        except Exception:
            pass
    try:
        return ImageFont.load_default(size=size)
    except TypeError:
        return ImageFont.load_default()


def _font_metrics(font) -> tuple[int, int, int]:
    """Return ``(ascent, descent, line_height)`` for a font."""
    try:
        ascent, descent = font.getmetrics()
        lh = int(ascent) + int(descent)
        if lh > 0:
            return int(ascent), int(descent), lh
    except Exception:
        pass
    try:
        bbox = font.getbbox("国Ag")
        lh = int(bbox[3] - bbox[1])
    except Exception:
        lh = 11
    lh = max(8, lh)
    return lh, 0, lh


_TOKEN_RE = re.compile(r"[A-Za-z0-9]+(?:['’\-][A-Za-z0-9]+)*|\s+|\n|.")


def _wrap_lines(text: str, font, max_width: int, draw: ImageDraw.ImageDraw) -> list[str]:
    """Wrap mixed CJK (per char) / Latin (per word) text to ``max_width``."""
    raw = str(text or "").strip()
    if not raw:
        return []

    def width_of(s: str) -> float:
        try:
            return float(draw.textlength(s, font=font))
        except Exception:
            return float(len(s)) * 10.0

    lines: list[str] = []
    current = ""

    def flush() -> None:
        nonlocal current
        stripped = current.rstrip()
        if stripped:
            lines.append(stripped)
        current = ""

    for token in _TOKEN_RE.findall(raw):
        if token == "\n":
            flush()
            continue
        if token.isspace():
            if current and not current.endswith(" "):
                candidate = current + " "
                if width_of(candidate) <= max_width:
                    current = candidate
                else:
                    flush()
            continue
        if width_of(token) > max_width:
            flush()
            piece = ""
            for ch in token:
                if not piece or width_of(piece + ch) <= max_width:
                    piece += ch
                else:
                    lines.append(piece)
                    piece = ch
            current = piece
            continue
        candidate = current + token
        if width_of(candidate) <= max_width or not current.strip():
            current = candidate
        else:
            flush()
            current = token
    flush()
    return lines


def _layout_title(
    draw: ImageDraw.ImageDraw,
    text: str,
    max_width: int,
    max_height: int,
    start_size: int,
    min_size: int = 18,
) -> dict | None:
    """Find the largest font size (<=3 lines) that fits the safe box."""
    if not str(text or "").strip():
        return None
    size = max(min_size, int(start_size))
    chosen = None
    while size >= min_size:
        font = _load_font(size)
        lines = _wrap_lines(text, font, max_width, draw)
        if len(lines) <= 3 and lines:
            _, _, lh = _font_metrics(font)
            line_gap = max(4, int(round(size * 0.16)))
            total = len(lines) * lh + max(0, len(lines) - 1) * line_gap
            if total <= max_height:
                chosen = (font, lines, lh, line_gap, total)
                break
        size -= 4
    if chosen is None:
        font = _load_font(min_size)
        lines = _wrap_lines(text, font, max_width, draw)[:3]
        _, _, lh = _font_metrics(font)
        line_gap = max(3, int(round(min_size * 0.16)))
        total = len(lines) * lh + max(0, len(lines) - 1) * line_gap
        chosen = (font, lines, lh, line_gap, total)
    font, lines, lh, line_gap, total = chosen
    return {"font": font, "lines": lines, "lh": lh, "line_gap": line_gap, "total": total}


def _rgb_luma(color: tuple[int, int, int]) -> float:
    r, g, b = color
    return 0.299 * r + 0.587 * g + 0.114 * b


def _parse_accent(value, default: tuple[int, int, int]) -> tuple[int, int, int]:
    if value is None:
        return default
    if isinstance(value, (tuple, list)) and len(value) == 3:
        try:
            return tuple(int(max(0, min(255, int(c)))) for c in value)  # type: ignore[return-value]
        except Exception as exc:
            raise ValueError(f"invalid accent color: {value!r}") from exc
    try:
        rgb = ImageColor.getrgb(str(value))
    except Exception as exc:
        raise ValueError(f"invalid accent color: {value!r}") from exc
    return int(rgb[0]), int(rgb[1]), int(rgb[2])


# ---------------------------------------------------------------------------
# Image composition helpers
# ---------------------------------------------------------------------------


def _normalize_focus(focus) -> tuple[float, float]:
    try:
        fx, fy = float(focus[0]), float(focus[1])
    except Exception:
        fx, fy = 0.5, 0.35
    if fx != fx:  # NaN
        fx = 0.5
    if fy != fy:
        fy = 0.35
    return min(1.0, max(0.0, fx)), min(1.0, max(0.0, fy))


def _cover_crop(img: Image.Image, size: tuple[int, int], focus: tuple[float, float]) -> Image.Image:
    width, height = size
    iw, ih = img.size
    if iw <= 0 or ih <= 0:
        return Image.new("RGB", size, (0, 0, 0))
    scale = max(width / iw, height / ih)
    nw = max(width, int(round(iw * scale)))
    nh = max(height, int(round(ih * scale)))
    resized = img.resize((nw, nh), Image.LANCZOS)
    fx, fy = focus
    left = int(round((nw - width) * fx))
    top = int(round((nh - height) * fy))
    left = max(0, min(nw - width, left))
    top = max(0, min(nh - height, top))
    return resized.crop((left, top, left + width, top + height))


def _blend_all(arr: np.ndarray, color, alpha: float) -> None:
    a = float(alpha)
    col = np.array(color, dtype=np.float32)[None, None, :]
    arr[:] = arr * (1.0 - a) + col * a


def _blend_rect(arr: np.ndarray, box: tuple[int, int, int, int], color, alpha: float) -> None:
    height, width = arr.shape[0], arr.shape[1]
    x0, y0, x1, y1 = (int(v) for v in box)
    x0 = max(0, min(width, x0))
    x1 = max(0, min(width, x1))
    y0 = max(0, min(height, y0))
    y1 = max(0, min(height, y1))
    if x1 <= x0 or y1 <= y0:
        return
    a = float(alpha)
    col = np.array(color, dtype=np.float32)[None, None, :]
    arr[y0:y1, x0:x1, :] = arr[y0:y1, x0:x1, :] * (1.0 - a) + col * a


def _blend_vertical_gradient(
    arr: np.ndarray, y0: int, y1: int, color, a0: float, a1: float
) -> None:
    height = arr.shape[0]
    y0 = max(0, min(height, int(y0)))
    y1 = max(0, min(height, int(y1)))
    if y1 <= y0:
        return
    t = np.linspace(0.0, 1.0, y1 - y0, dtype=np.float32)
    alpha = (float(a0) + (float(a1) - float(a0)) * t)[:, None, None]
    col = np.array(color, dtype=np.float32)[None, None, :]
    arr[y0:y1] = arr[y0:y1] * (1.0 - alpha) + col * alpha


def _draw_grid(arr: np.ndarray, accent, alpha: float = 0.16, spacing: int = 72) -> None:
    height, width = arr.shape[0], arr.shape[1]
    col = np.array(accent, dtype=np.float32)[None, None, :]
    a = float(alpha)
    for x in range(spacing // 2, width, spacing):
        x0 = max(0, x - 1)
        x1 = min(width, x + 1)
        if x1 > x0:
            arr[:, x0:x1, :] = arr[:, x0:x1, :] * (1.0 - a) + col * a
    for y in range(spacing // 2, height, spacing):
        y0 = max(0, y - 1)
        y1 = min(height, y + 1)
        if y1 > y0:
            arr[y0:y1, :, :] = arr[y0:y1, :, :] * (1.0 - a) + col * a


def _apply_theme(
    arr: np.ndarray, theme: str, style: dict, ratio: str, width: int, height: int
) -> np.ndarray:
    accent = style["accent"]
    panel = style["panel"]
    landscape = ratio in ("4:3", "16:9")
    if landscape:
        if theme == "editorial-dark":
            arr *= 0.62
            _blend_vertical_gradient(arr, int(height * 0.40), height, panel, 0.0, 0.90)
        elif theme == "clean-light":
            _blend_all(arr, panel, 0.72)
            _blend_vertical_gradient(arr, int(height * 0.42), height, panel, 0.80, 0.97)
        elif theme == "tech-grid":
            arr *= 0.56
            _blend_all(arr, (10, 16, 24), 0.20)
            _draw_grid(arr, accent, alpha=0.16, spacing=72)
            _blend_vertical_gradient(arr, int(height * 0.44), height, panel, 0.0, 0.92)
        else:  # warm-card
            _blend_all(arr, panel, 0.55)
            _blend_vertical_gradient(arr, int(height * 0.42), height, panel, 0.82, 0.96)
    else:
        panel_y = int(height * 0.55)
        if theme == "editorial-dark":
            arr *= 0.68
            _blend_rect(arr, (0, panel_y, width, height), panel, 0.93)
        elif theme == "clean-light":
            _blend_all(arr, panel, 0.72)
            _blend_rect(arr, (0, panel_y, width, height), panel, 0.95)
        elif theme == "tech-grid":
            arr *= 0.60
            _blend_all(arr, (10, 16, 24), 0.20)
            _draw_grid(arr, accent, alpha=0.15, spacing=72)
            _blend_rect(arr, (0, panel_y, width, height), panel, 0.94)
        else:  # warm-card
            _blend_all(arr, panel, 0.55)
            _blend_rect(arr, (0, panel_y, width, height), panel, 0.95)
    return arr


def _draw_frame(draw: ImageDraw.ImageDraw, theme: str, style: dict, width: int, height: int) -> None:
    shortest = min(width, height)
    if theme == "clean-light":
        inset = max(14, int(round(shortest * 0.022)))
        line_w = max(2, int(round(shortest * 0.0035)))
        draw.rectangle(
            [inset, inset, width - 1 - inset, height - 1 - inset],
            outline=style["border"],
            width=line_w,
        )
    elif theme == "warm-card":
        inset = max(20, int(round(shortest * 0.03)))
        line_w = max(6, int(round(shortest * 0.009)))
        radius = max(18, int(round(shortest * 0.045)))
        draw.rounded_rectangle(
            [inset, inset, width - 1 - inset, height - 1 - inset],
            radius=radius,
            outline=style["border"],
            width=line_w,
        )


def _draw_badge(
    draw: ImageDraw.ImageDraw,
    badge: str,
    style: dict,
    accent: tuple[int, int, int],
    width: int,
    height: int,
) -> None:
    text = str(badge or "").strip()
    if not text:
        return
    font_size = max(20, int(round(min(width, height) * 0.03)))
    font = _load_font(font_size)
    _, _, line_h = _font_metrics(font)
    try:
        text_w = float(draw.textlength(text, font=font))
    except Exception:
        text_w = float(len(text)) * font_size
    pad_x = max(10, int(round(font_size * 0.65)))
    pad_y = max(6, int(round(font_size * 0.35)))
    margin_x = max(16, int(round(width * 0.045)))
    margin_y = max(14, int(round(height * 0.035)))
    x1 = int(round(width - margin_x))
    x0 = int(round(x1 - text_w - 2 * pad_x))
    y0 = int(round(margin_y))
    y1 = int(round(y0 + line_h + 2 * pad_y))
    x0 = max(0, x0)
    radius = max(8, int(round((y1 - y0) * 0.32)))
    fg = (20, 20, 20) if _rgb_luma(accent) > 140.0 else (250, 250, 250)
    draw.rounded_rectangle([x0, y0, x1, y1], radius=radius, fill=accent)
    draw.text((x0 + pad_x, y0 + pad_y), text, font=font, fill=fg)


def _draw_text_block(
    draw: ImageDraw.ImageDraw,
    *,
    title: str,
    subtitle: str | None,
    style: dict,
    accent: tuple[int, int, int],
    width: int,
    height: int,
    ratio: str,
) -> None:
    landscape = ratio in ("4:3", "16:9")
    if landscape:
        left = int(round(width * 0.065))
        bottom_limit = int(round(height * 0.90))
        max_height = int(round(height * 0.44))
        top_limit = None
    else:
        left = int(round(width * 0.07))
        bottom_limit = int(round(height * 0.88))  # keep bottom 12% clear for platform UI
        top_limit = int(round(height * 0.59))  # below the 55% image area
        max_height = bottom_limit - top_limit
    right_margin = left
    bar_w = max(8, int(round(width * 0.009)))
    gap = max(14, int(round(width * 0.022)))
    title_x = left + bar_w + gap
    title_w = max(120, width - title_x - right_margin)

    sub_font = None
    sub_lines: list[str] = []
    sub_lh = 0
    sub_gap = 0
    sub_total = 0
    sub_title_gap = 0
    subtitle_text = str(subtitle or "").strip()
    if subtitle_text:
        sub_size = max(18, int(round(min(width, height) * 0.032)))
        sub_font = _load_font(sub_size)
        _, _, sub_lh = _font_metrics(sub_font)
        sub_lines = _wrap_lines(subtitle_text, sub_font, title_w, draw)[:2]
        sub_gap = max(4, int(round(sub_lh * 0.22)))
        sub_total = (
            len(sub_lines) * sub_lh + max(0, len(sub_lines) - 1) * sub_gap if sub_lines else 0
        )
        sub_title_gap = max(8, int(round(sub_lh * 0.55))) if sub_lines else 0

    title_text = str(title or "").strip()
    start_size = max(40, int(round(min(width, height) * 0.105)))
    title_layout = None
    if title_text:
        available_for_title = max_height - (sub_total + sub_title_gap if sub_lines else 0)
        title_layout = _layout_title(
            draw,
            title_text,
            title_w,
            max(48, available_for_title),
            start_size,
            min_size=18,
        )

    title_total = title_layout["total"] if title_layout else 0
    if title_total and sub_lines:
        block_total = title_total + sub_title_gap + sub_total
    elif title_total:
        block_total = title_total
    else:
        block_total = sub_total
    if block_total <= 0:
        return

    if landscape:
        block_top = bottom_limit - block_total
    else:
        available = bottom_limit - (top_limit or 0)
        block_top = (top_limit or 0) + max(0, (available - block_total) // 2)

    # Accent bar next to the title block.
    bar_height = title_total if title_total else block_total
    draw.rectangle(
        [left, block_top, left + bar_w, block_top + bar_height],
        fill=accent,
    )

    y = block_top
    if title_layout:
        font = title_layout["font"]
        for line in title_layout["lines"]:
            draw.text((title_x, y), line, font=font, fill=style["text"])
            y += title_layout["lh"] + title_layout["line_gap"]

    if sub_lines and sub_font is not None:
        y = block_top + title_total + (sub_title_gap if title_layout else 0)
        for line in sub_lines:
            draw.text((title_x, y), line, font=sub_font, fill=style["muted"])
            y += sub_lh + sub_gap


# ---------------------------------------------------------------------------
# Public render API
# ---------------------------------------------------------------------------


def render_cover(
    frame_path,
    out_path,
    *,
    title,
    theme: str = "tech-grid",
    ratio: str = "4:3",
    subtitle: str | None = None,
    badge: str = "中文配音",
    focus: tuple[float, float] = (0.5, 0.35),
    accent: str | tuple[int, int, int] | None = None,
) -> dict:
    """Render one themed cover PNG from ``frame_path`` into ``out_path``."""
    if theme not in COVER_THEMES:
        raise ValueError(
            f"unknown theme {theme!r}; valid themes: {', '.join(COVER_THEMES)}"
        )
    if ratio not in COVER_RATIOS:
        raise ValueError(
            f"unknown ratio {ratio!r}; valid ratios: {', '.join(COVER_RATIOS)}"
        )

    style = dict(_THEME_STYLES[theme])
    style["accent"] = _parse_accent(accent, style["accent"])  # type: ignore[arg-type]
    accent_rgb = style["accent"]
    width, height = COVER_RATIOS[ratio]
    fx, fy = _normalize_focus(focus)

    with Image.open(frame_path) as src:
        base = src.convert("RGB")
    cropped = _cover_crop(base, (width, height), (fx, fy))

    arr = np.asarray(cropped, dtype=np.float32).copy()
    arr = _apply_theme(arr, theme, style, ratio, width, height)
    canvas = Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8), "RGB")

    draw = ImageDraw.Draw(canvas)
    _draw_frame(draw, theme, style, width, height)
    _draw_text_block(
        draw,
        title=title,
        subtitle=subtitle,
        style=style,
        accent=accent_rgb,  # type: ignore[arg-type]
        width=width,
        height=height,
        ratio=ratio,
    )
    _draw_badge(
        draw,
        badge,
        style,
        accent_rgb,  # type: ignore[arg-type]
        width,
        height,
    )

    out = Path(out_path)
    out.parent.mkdir(parents=True, exist_ok=True)
    canvas.save(out, format="PNG")

    return {
        "ratio": ratio,
        "path": str(out),
        "width": int(width),
        "height": int(height),
        "theme": theme,
        "title": str(title),
        "focus": [float(fx), float(fy)],
    }


def render_covers(
    frame_path,
    workdir,
    *,
    title,
    ratios: Sequence[str] = ("4:3", "3:4"),
    theme: str = "tech-grid",
    badge: str = "中文配音",
    subtitle: str | None = None,
    focus: tuple[float, float] = (0.5, 0.35),
    accent: str | tuple[int, int, int] | None = None,
) -> list[dict]:
    """Render several ratio covers into ``workdir`` with fixed file names."""
    if theme not in COVER_THEMES:
        raise ValueError(
            f"unknown theme {theme!r}; valid themes: {', '.join(COVER_THEMES)}"
        )
    ratio_list = tuple(ratios)
    for r in ratio_list:
        if r not in COVER_RATIOS:
            raise ValueError(
                f"unknown ratio {r!r}; valid ratios: {', '.join(COVER_RATIOS)}"
            )

    wd = Path(workdir)
    wd.mkdir(parents=True, exist_ok=True)
    results: list[dict] = []
    for r in ratio_list:
        out = wd / f"cover_{r.replace(':', 'x')}.png"
        info = render_cover(
            frame_path,
            out,
            title=title,
            theme=theme,
            ratio=r,
            subtitle=subtitle,
            badge=badge,
            focus=focus,
            accent=accent,
        )
        if not out.is_file() or out.stat().st_size <= 0:
            raise RuntimeError(f"cover image was not written: {out}")
        results.append(info)
    return results
