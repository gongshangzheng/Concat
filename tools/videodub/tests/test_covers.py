"""Offline tests for dubpipe.covers (Pillow + numpy only, no ffmpeg needed)."""
from __future__ import annotations

from pathlib import Path

import numpy as np
import pytest
from PIL import Image, ImageDraw, ImageFilter

from dubpipe import covers


def _make_frame(path: Path, size: tuple[int, int] = (640, 480)) -> Path:
    """Deterministic colourful synthetic frame with clear structure."""
    width, height = size
    img = Image.new("RGB", (width, height), (32, 78, 128))
    draw = ImageDraw.Draw(img)
    for i in range(0, width, max(20, width // 12)):
        draw.rectangle([i, 0, i + max(8, width // 24), height], fill=(198, 120, 64))
    draw.ellipse(
        [width * 0.25, height * 0.18, width * 0.75, height * 0.78],
        fill=(232, 222, 198),
    )
    img.save(path, format="PNG")
    return path


def _stripes(size: tuple[int, int] = (320, 240), period: int = 16) -> Image.Image:
    img = Image.new("RGB", size, (255, 255, 255))
    draw = ImageDraw.Draw(img)
    width, height = size
    for i in range(0, width, period):
        draw.rectangle([i, 0, i + period // 2 - 1, height], fill=(0, 0, 0))
    return img


@pytest.fixture()
def frame(tmp_path: Path) -> Path:
    return _make_frame(tmp_path / "frame.png")


# (1) all themes on 4:3 and 3:4 ------------------------------------------------


@pytest.mark.parametrize("theme", covers.COVER_THEMES)
@pytest.mark.parametrize("ratio", ["4:3", "3:4"])
def test_render_cover_themes_and_sizes(frame: Path, tmp_path: Path, theme: str, ratio: str):
    out = tmp_path / f"cover_{theme}_{ratio.replace(':', 'x')}.png"
    info = covers.render_cover(
        frame,
        out,
        title="多比例主题封面测试",
        subtitle="副标题一眼看懂",
        theme=theme,
        ratio=ratio,
    )
    assert out.is_file()
    assert out.stat().st_size > 1000
    with Image.open(out) as img:
        assert img.format == "PNG"
        assert img.size == covers.COVER_RATIOS[ratio]
    assert info["ratio"] == ratio
    assert info["theme"] == theme
    assert info["width"] == covers.COVER_RATIOS[ratio][0]
    assert info["height"] == covers.COVER_RATIOS[ratio][1]


# (2) render_covers default and all four ratios ---------------------------------


def test_render_covers_default_and_all_ratios(frame: Path, tmp_path: Path):
    default_dir = tmp_path / "default"
    default_dir.mkdir()
    results = covers.render_covers(frame, default_dir, title="封面标题")
    assert [r["ratio"] for r in results] == ["4:3", "3:4"]
    assert sorted(p.name for p in default_dir.glob("*.png")) == [
        "cover_3x4.png",
        "cover_4x3.png",
    ]
    assert all(Path(r["path"]).is_file() for r in results)

    all_dir = tmp_path / "all"
    all_dir.mkdir()
    ratios = ("4:3", "3:4", "16:9", "9:16")
    results_all = covers.render_covers(
        frame,
        all_dir,
        title="封面标题",
        ratios=ratios,
        theme="editorial-dark",
    )
    assert [r["ratio"] for r in results_all] == list(ratios)
    assert {p.name for p in all_dir.glob("*.png")} == {
        "cover_4x3.png",
        "cover_3x4.png",
        "cover_16x9.png",
        "cover_9x16.png",
    }
    for info in results_all:
        assert info["width"] == covers.COVER_RATIOS[info["ratio"]][0]
        assert info["height"] == covers.COVER_RATIOS[info["ratio"]][1]
        with Image.open(info["path"]) as img:
            assert img.size == covers.COVER_RATIOS[info["ratio"]]


# (3) invalid theme / ratio -----------------------------------------------------


def test_invalid_theme_and_ratio_raise_value_error(frame: Path, tmp_path: Path):
    with pytest.raises(ValueError) as exc_theme:
        covers.render_cover(frame, tmp_path / "bad_theme.png", title="标题", theme="neon")
    message = str(exc_theme.value)
    for theme in covers.COVER_THEMES:
        assert theme in message
    assert not (tmp_path / "bad_theme.png").exists()

    with pytest.raises(ValueError) as exc_ratio:
        covers.render_cover(frame, tmp_path / "bad_ratio.png", title="标题", ratio="1:1")
    message = str(exc_ratio.value)
    for ratio in covers.COVER_RATIOS:
        assert ratio in message

    with pytest.raises(ValueError) as exc_ratios:
        covers.render_covers(frame, tmp_path / "bad", title="标题", ratios=("5:4",))
    assert "5:4" in str(exc_ratios.value) or "4:3" in str(exc_ratios.value)

    with pytest.raises(ValueError):
        covers.render_covers(frame, tmp_path / "bad", title="标题", theme="nope")


# (4) return dict and out-of-range focus ---------------------------------------


def test_render_cover_return_dict_and_focus(frame: Path, tmp_path: Path):
    out = tmp_path / "cover.png"
    info = covers.render_cover(frame, out, title="标题", focus=(1.4, -0.3))
    for key in ("ratio", "path", "width", "height", "theme", "title", "focus"):
        assert key in info
    assert info["ratio"] == "4:3"
    assert info["theme"] == "tech-grid"
    assert Path(info["path"]) == out
    assert info["title"] == "标题"
    assert len(info["focus"]) == 2
    assert 0.0 <= info["focus"][0] <= 1.0 and 0.0 <= info["focus"][1] <= 1.0

    # Custom accent hex override works and is accepted by render_covers too.
    custom = covers.render_cover(
        frame,
        tmp_path / "custom_accent.png",
        title="标题",
        theme="warm-card",
        ratio="3:4",
        accent="#ff00aa",
    )
    assert Path(custom["path"]).is_file()
    results = covers.render_covers(
        frame,
        tmp_path / "with_accent",
        title="标题",
        ratios=("16:9",),
        accent="#00ffaa",
    )
    assert len(results) == 1
    assert Path(results[0]["path"]).is_file()


# (5) frame selection: black / blurred rejected, all-black fallback -------------


def test_select_cover_frame_skips_black_and_blurred(frame: Path, tmp_path: Path, monkeypatch):
    clear = _stripes()
    blurred = clear.filter(ImageFilter.GaussianBlur(radius=30))

    def fake_extract(video, t, out):
        index = int(round(float(t)))
        if index == 1:
            img = Image.new("RGB", (320, 240), (0, 0, 0))
        elif index == 2:
            img = blurred
        else:
            img = clear
        path = Path(out)
        path.parent.mkdir(parents=True, exist_ok=True)
        img.save(path, format="PNG")
        return path

    monkeypatch.setattr(covers, "_extract_frame", fake_extract)

    workdir = tmp_path / "pick"
    selected, meta = covers.select_cover_frame(
        "fake.mp4",
        10,
        sample_fractions=(0.1, 0.2, 0.3),
        workdir=workdir,
    )
    assert Path(selected).is_file()
    assert meta["frame_time"] == pytest.approx(3.0)
    assert meta["luminance"] >= 16.0
    assert meta["sharpness"] >= 2.0
    assert isinstance(meta["luminance"], float)
    assert isinstance(meta["sharpness"], float)
    saved = workdir / "cover_frame.png"
    assert saved.is_file()
    with Image.open(saved) as img:
        assert img.size == (320, 240)


def test_select_cover_frame_falls_back_to_sharpest_when_all_black(
    tmp_path: Path, monkeypatch
):
    rng = np.random.default_rng(7)
    # All frames are black-ish (luminance far below 16) but differ in noise
    # sharpness; fallback must pick the sharpest, not raise.
    frames = {
        1: np.zeros((120, 160, 3), dtype=np.uint8),
        2: rng.integers(0, 3, size=(120, 160, 3), dtype=np.uint8),
        3: rng.integers(0, 8, size=(120, 160, 3), dtype=np.uint8),
    }

    def fake_extract(video, t, out):
        index = int(round(float(t)))
        path = Path(out)
        path.parent.mkdir(parents=True, exist_ok=True)
        Image.fromarray(frames[index], "RGB").save(path, format="PNG")
        return path

    monkeypatch.setattr(covers, "_extract_frame", fake_extract)
    selected, meta = covers.select_cover_frame(
        "fake.mp4",
        10,
        sample_fractions=(0.1, 0.2, 0.3),
    )
    assert Path(selected).is_file()
    assert meta["frame_time"] == pytest.approx(3.0)
    assert meta["luminance"] < 16.0


# (6) long title still renders at the requested size ----------------------------


def test_long_title_does_not_overflow_or_change_size(frame: Path, tmp_path: Path):
    long_title = "这是一个需要逐级缩小字号并自动换行的超长中文封面标题用来验证渲染器在标题超过四十个汉字时依然稳定且不越界"
    assert len(long_title) > 40

    out = tmp_path / "long.png"
    info = covers.render_cover(frame, out, title=long_title, theme="clean-light", ratio="3:4")
    assert info["title"] == long_title
    with Image.open(out) as img:
        assert img.size == covers.COVER_RATIOS["3:4"]

    # Bottom 12% platform UI safe zone must stay free of title text: compare it
    # against a render with an empty title in the same theme/ratio.
    empty = tmp_path / "empty.png"
    covers.render_cover(frame, empty, title="", badge="", theme="clean-light", ratio="3:4")
    full = tmp_path / "full.png"
    covers.render_cover(frame, full, title=long_title, badge="", theme="clean-light", ratio="3:4")
    with Image.open(empty) as a, Image.open(full) as b:
        arr_a = np.asarray(a.convert("RGB"))
        arr_b = np.asarray(b.convert("RGB"))
    height = arr_a.shape[0]
    safe_top = int(round(height * 0.88))
    assert np.array_equal(arr_a[safe_top:], arr_b[safe_top:])
    assert not np.array_equal(arr_a, arr_b)


# (7) badge and title are actually painted --------------------------------------


def test_title_and_badge_are_actually_drawn(frame: Path, tmp_path: Path):
    def render(name: str, title: str, badge: str) -> bytes:
        out = tmp_path / f"{name}.png"
        covers.render_cover(
            frame,
            out,
            title=title,
            badge=badge,
            theme="tech-grid",
            ratio="4:3",
        )
        return out.read_bytes()

    base = render("base", "", "")
    badge_only = render("badge_only", "", "中文配音")
    title_only = render("title_only", "中文配音测试", "")
    both = render("both", "中文配音测试", "中文配音")

    assert badge_only != base
    assert title_only != base
    assert both != badge_only
    assert both != title_only
    # Determinism: rendering the same inputs yields identical bytes.
    assert both == render("both_again", "中文配音测试", "中文配音")
