from __future__ import annotations

import json
import pathlib

from dubpipe.subtitle import make_subtitles
from dubpipe.utils import wrap_zh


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


def test_make_subtitles_writes_wide_chinese_lines(tmp_path):
    zh = "一二三四五六七八九十一二三四五六七八九十一二"
    (tmp_path / "03_translate.json").write_text(
        json.dumps({"segments": [{"start": 1.0, "end": 3.0, "en": "A short line.", "zh": zh}]}),
        encoding="utf-8",
    )
    out = make_subtitles(tmp_path)
    zh_srt = pathlib.Path(out["zh"]).read_text(encoding="utf-8")
    bi_srt = pathlib.Path(out["bilingual"]).read_text(encoding="utf-8")
    assert f"00:00:01,000 --> 00:00:03,000\n{zh}\n" in zh_srt
    assert f"A short line.\n{zh}\n" in bi_srt
