from __future__ import annotations

import json
import pathlib

import pytest

from dubpipe import subtitle as subtitle_mod
from dubpipe.subtitle import (
    _single_line_cues,
    bar_geometry,
    build_bar_ass,
    burn_subtitles,
    make_subtitles,
)
from dubpipe.utils import display_width, split_single_line, strip_pronunciation_annotations, wrap_zh


def test_wrap_zh_uses_line_width_before_breaking_at_punctuation():
    text = "不是 CD 的 44100，也不是笔记本麦克风的 48000，而是 16000。"
    assert wrap_zh(text, 28) == [
        "不是 CD 的 44100，也不是笔记本麦克风的",
        "48000，而是 16000。",
    ]
    wide = "一二三四五六七八九十一二三四五六七八九十一二"
    assert wrap_zh(wide, 28) == [wide]


def test_wrap_zh_keeps_every_character_and_never_starts_with_punctuation():
    text = "这是第一句，然后还有第二句，接着是第三句，最后以一句很长的结尾结束。"
    lines = wrap_zh(text, 28)
    assert len(lines) <= 2
    assert all(len(line) <= 28 for line in lines)
    assert "".join(lines) == text
    assert all(line[0] not in "，,。；;、！!？?：:）)」』》”’" for line in lines)


def test_split_single_line_splits_wide_text_at_punctuation_within_width():
    text = "用 48000 赫兹，传输、存储和计算的采样点都变成三倍，却几乎没好处。"
    chunks = split_single_line(text, 64)
    assert len(chunks) == 2
    assert all(display_width(chunk) <= 64 for chunk in chunks)
    assert all(chunk[0] not in "，,。；;、！!？?：:）)」』》”’" for chunk in chunks)
    assert "".join("".join(chunks).split()) == "".join(text.split())
    assert chunks[0][-1] in "，,。；;、！!？?：:"


def test_single_line_cues_share_segment_time_by_display_width():
    segs = [
        {
            "start": 1.0,
            "end": 5.0,
            "zh": "用 48000 赫兹，传输、存储和计算的采样点都变成三倍，却几乎没好处。",
            "en": "x",
        },
        {"start": 5.0, "end": 6.0, "zh": "短句。", "en": "Short."},
    ]
    cues = _single_line_cues(segs, 64)
    assert len(cues) == 3
    first, second, third = cues
    assert first[0] == pytest.approx(1.0)
    assert first[1] == pytest.approx(second[0])
    assert second[1] == pytest.approx(5.0)
    assert first[1] > 1.0 and first[1] < 5.0
    assert third == (5.0, 6.0, "短句。")
    for cue in cues:
        assert "\n" not in cue[2]


def test_make_subtitles_writes_deliverables_and_single_line_burn_cues(tmp_path):
    zh = "一二三四五六七八九十一二三四五六七八九十一二"
    long_zh = "用 48000 赫兹，传输、存储和计算的采样点都变成三倍，却几乎没好处。"
    (tmp_path / "03_translate.json").write_text(
        json.dumps(
            {
                "segments": [
                    {"start": 1.0, "end": 3.0, "en": "A short line.", "zh": zh},
                    {"start": 3.0, "end": 7.0, "en": "A long line.", "zh": long_zh},
                ]
            }
        ),
        encoding="utf-8",
    )
    out = make_subtitles(tmp_path)
    zh_srt = pathlib.Path(out["zh"]).read_text(encoding="utf-8")
    bi_srt = pathlib.Path(out["bilingual"]).read_text(encoding="utf-8")
    single_srt = pathlib.Path(out["single"]).read_text(encoding="utf-8")
    assert f"00:00:01,000 --> 00:00:03,000\n{zh}\n" in zh_srt
    assert f"A short line.\n{zh}\n" in bi_srt
    # The deliverable SRT stays one cue per translated segment; burn cues split.
    assert zh_srt.count(" --> ") == 2
    assert bi_srt.count(" --> ") == 2
    assert single_srt.count(" --> ") == 3
    cues = subtitle_mod._parse_srt(single_srt)
    assert len(cues) == 3
    assert all(display_width(cue["text"]) <= 64 and "\n" not in cue["text"] for cue in cues)
    assert all(cue["text"][0] not in "，,。；;、！!？?：:）)」』》”’" for cue in cues)


def test_pronunciation_annotations_are_hidden_from_subtitles(tmp_path):
    annotated = "采样<率|LV4>是 16000 赫兹。"
    assert strip_pronunciation_annotations(annotated) == "采样率是 16000 赫兹。"
    (tmp_path / "03_translate.json").write_text(
        json.dumps(
            {
                "segments": [
                    {"start": 0.0, "end": 2.0, "en": "Sampling rate is 16000 Hz.", "zh": annotated}
                ]
            },
            ensure_ascii=False,
        ),
        encoding="utf-8",
    )
    out = make_subtitles(tmp_path)
    for key in ("zh", "bilingual", "single"):
        text = pathlib.Path(out[key]).read_text(encoding="utf-8")
        assert "<" not in text and "|" not in text and "LV4" not in text
        assert "采样率是 16000 赫兹。" in text


def test_bar_geometry_and_ass_center_single_lines_in_the_bar():
    geo = bar_geometry(1920, 1080)
    assert geo["font_px"] == 56
    assert geo["bar_h"] == 152 and geo["bar_h"] % 2 == 0
    assert geo["out_h"] == 1232
    assert geo["margin_v"] == 42
    ass = build_bar_ass(
        [{"start": 1.25, "end": 3.5, "text": "第一句，单行字幕。"}],
        geo,
    )
    assert "PlayResX: 1920" in ass and "PlayResY: 1232" in ass
    assert "WrapStyle: 2" in ass
    assert ",56,&H00FFFFFF" in ass or ",Microsoft YaHei,56," in ass
    assert ",2,77,77,42,1" in ass
    assert "Dialogue: 0,0:00:01.25,0:00:03.50,Default,,0,0,0,,第一句，单行字幕。" in ass


def test_burn_overlay_and_bar_invoke_expected_filters(tmp_path, monkeypatch):
    wd = tmp_path / "run"
    (wd / "subs").mkdir(parents=True)
    (wd / "final.mp4").write_bytes(b"fake")
    srt = wd / "subs" / "zh.single.srt"
    srt.write_text("1\n00:00:01,000 --> 00:00:02,000\n第一句。\n", encoding="utf-8")
    calls = []

    def fake_run(cmd, cwd=None, **kwargs):
        calls.append((cmd, cwd))

    monkeypatch.setattr(subtitle_mod, "run", fake_run)
    monkeypatch.setattr(subtitle_mod, "_video_size", lambda path: (1920, 1080))

    overlay = burn_subtitles(wd, srt, layout="overlay")
    assert overlay == wd / "final_subbed.mp4"
    assert "subtitles=subs/zh.single.srt:force_style=" in calls[-1][0][calls[-1][0].index("-vf") + 1]
    assert "-pix_fmt" in calls[-1][0]

    bar = burn_subtitles(wd, srt, layout="bar")
    assert bar == wd / "final_subbed.mp4"
    assert "pad=iw:ih+152:0:0:black,ass=subs/zh.bar.ass" in calls[-1][0][calls[-1][0].index("-vf") + 1]
    assert (wd / "subs" / "zh.bar.ass").is_file()
    with pytest.raises(ValueError):
        burn_subtitles(wd, srt, layout="side")
