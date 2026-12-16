from __future__ import annotations

import json

import pytest

from dubpipe import segment_fix
from dubpipe.asr import _split_by_words
from dubpipe.utils import read_json, write_json


def _write_asr(workdir, segments, language="en", duration=30.0, model="stub"):
    write_json(workdir / "02_asr.json", {
        "language": language,
        "duration": duration,
        "model": model,
        "segments": segments,
    })


def _stub_ops(monkeypatch, ops):
    calls = []

    def fake(segments):
        calls.append(segments)
        return ops

    monkeypatch.setattr(segment_fix, "_chat_ops", fake)
    return calls


def test_merge_legal(tmp_path, monkeypatch):
    segs = [
        {"id": 0, "start": 0.0, "end": 2.0, "text": "first half"},
        {"id": 1, "start": 2.0, "end": 3.5, "text": "second half"},
        {"id": 2, "start": 3.5, "end": 5.0, "text": "other"},
    ]
    _write_asr(tmp_path, segs)
    _stub_ops(monkeypatch, [{"op": "merge", "ids": [0, 1]}])

    data = segment_fix.fix_segments(tmp_path)

    assert data["fixed"] is True
    assert data["operations_applied"] == 1
    assert data["warnings"] == []
    out = data["segments"]
    assert [s["id"] for s in out] == [0, 1]
    assert out[0] == {"id": 0, "start": 0.0, "end": 3.5, "text": "first half second half"}
    assert out[1] == {"id": 1, "start": 3.5, "end": 5.0, "text": "other"}
    assert read_json(tmp_path / "02_segments.json") == data


def test_merge_invalid_warns_and_keeps_valid_ops(tmp_path, monkeypatch):
    segs = [
        {"id": 0, "start": 0.0, "end": 7.0, "text": "zero"},
        {"id": 1, "start": 7.0, "end": 14.0, "text": "one"},
        {"id": 2, "start": 14.0, "end": 15.0, "text": "x" * 60},
        {"id": 3, "start": 15.0, "end": 16.0, "text": "y" * 60},
        {"id": 4, "start": 16.0, "end": 17.0, "text": "tail a"},
        {"id": 5, "start": 17.0, "end": 18.0, "text": "tail b"},
    ]
    _write_asr(tmp_path, segs)
    _stub_ops(monkeypatch, [
        {"op": "merge", "ids": [0, 2]},  # not consecutive
        {"op": "merge", "ids": [0, 1]},  # > 12s
        {"op": "merge", "ids": [2, 3]},  # > 110 chars
        {"op": "merge", "ids": [4, 5]},  # valid
    ])

    data = segment_fix.fix_segments(tmp_path)

    assert data["fixed"] is True
    assert data["operations_applied"] == 1
    assert len(data["warnings"]) == 3
    assert all("merge" in w for w in data["warnings"])
    out = data["segments"]
    assert len(out) == 5
    assert out[-1] == {"id": 4, "start": 16.0, "end": 18.0, "text": "tail a tail b"}
    assert [s["id"] for s in out] == list(range(5))


def test_split_with_words(tmp_path, monkeypatch):
    words = [
        {"s": 0.0, "e": 1.0, "w": "Hello "},
        {"s": 1.0, "e": 2.0, "w": "world. "},
        {"s": 2.0, "e": 3.0, "w": "Goodbye "},
        {"s": 3.0, "e": 4.0, "w": "world."},
    ]
    segs = [
        {"id": 0, "start": 0.0, "end": 15.0, "text": "Hello world. Goodbye world.", "words": words},
    ]
    _write_asr(tmp_path, segs)
    _stub_ops(monkeypatch, [{"op": "split", "id": 0, "parts": ["Hello world.", "Goodbye world."]}])

    data = segment_fix.fix_segments(tmp_path)

    assert data["fixed"] is True
    assert data["operations_applied"] == 1
    assert data["warnings"] == []
    out = data["segments"]
    assert [s["id"] for s in out] == [0, 1]
    assert [s["text"] for s in out] == ["Hello world.", "Goodbye world."]
    # Boundary after "Hello world." is the end of the second word (2.0s).
    assert out[0] == {"id": 0, "start": 0.0, "end": 2.0, "text": "Hello world."}
    assert out[1] == {"id": 1, "start": 2.0, "end": 15.0, "text": "Goodbye world."}
    assert out[0]["start"] < out[0]["end"] <= out[1]["start"] < out[1]["end"]
    assert all(set(s) == {"id", "start", "end", "text"} for s in out)


def test_split_without_words_uses_char_ratio(tmp_path, monkeypatch):
    _write_asr(tmp_path, [
        {"id": 0, "start": 0.0, "end": 10.0, "text": "abcdefgh"},
    ])
    _stub_ops(monkeypatch, [{"op": "split", "id": 0, "parts": ["ab", "cdef", "gh"]}])

    data = segment_fix.fix_segments(tmp_path)

    assert data["fixed"] is True
    assert data["operations_applied"] == 1
    out = data["segments"]
    assert [s["id"] for s in out] == [0, 1, 2]
    assert out[0] == {"id": 0, "start": 0.0, "end": 2.5, "text": "ab"}
    assert out[1] == {"id": 1, "start": 2.5, "end": 7.5, "text": "cdef"}
    assert out[2] == {"id": 2, "start": 7.5, "end": 10.0, "text": "gh"}


def test_split_invalid_parts_and_word_boundary(tmp_path, monkeypatch):
    words = [
        {"s": 0.0, "e": 1.0, "w": "Hello "},
        {"s": 1.0, "e": 2.0, "w": "world. "},
        {"s": 2.0, "e": 3.0, "w": "Goodbye "},
        {"s": 3.0, "e": 4.0, "w": "world."},
    ]
    segs = [
        {"id": 0, "start": 0.0, "end": 5.0, "text": "Hello world. Goodbye world.", "words": words},
    ]
    _write_asr(tmp_path, segs)
    _stub_ops(monkeypatch, [
        {"op": "split", "id": 0, "parts": ["Hello world.", "Goodbye there."]},  # text mismatch
        {"op": "split", "id": 0, "parts": ["Hello world. Good", "bye world."]},  # cuts inside word
    ])

    data = segment_fix.fix_segments(tmp_path)

    assert data["fixed"] is False
    assert data["operations_applied"] == 0
    assert len(data["warnings"]) == 2
    assert all("split" in w for w in data["warnings"])
    assert data["segments"] == [{"id": 0, "start": 0.0, "end": 5.0, "text": "Hello world. Goodbye world."}]


def test_llm_exception_falls_back(tmp_path, monkeypatch):
    segs = [
        {"id": 0, "start": 0.0, "end": 1.0, "text": "hello there"},
        {"id": 1, "start": 1.0, "end": 2.5, "text": "second part"},
    ]
    _write_asr(tmp_path, segs)

    def boom(_segments):
        raise RuntimeError("gateway down")

    monkeypatch.setattr(segment_fix, "_chat_ops", boom)

    data = segment_fix.fix_segments(tmp_path)  # must not raise

    assert data["fixed"] is False
    assert data["operations_applied"] == 0
    assert any("LLM 调用失败，保留原分段" in w and "gateway down" in w for w in data["warnings"])
    assert data["segments"] == segs
    assert read_json(tmp_path / "02_segments.json") == data


def test_cache_and_force(tmp_path, monkeypatch):
    _write_asr(tmp_path, [
        {"id": 0, "start": 0.0, "end": 1.0, "text": "hello there"},
        {"id": 1, "start": 1.0, "end": 2.5, "text": "second part"},
    ])
    calls = _stub_ops(monkeypatch, [])

    first = segment_fix.fix_segments(tmp_path)
    assert len(calls) == 1

    second = segment_fix.fix_segments(tmp_path)
    assert len(calls) == 1
    assert second == first

    third = segment_fix.fix_segments(tmp_path, force=True)
    assert len(calls) == 2
    assert third["fixed"] is False


def test_use_llm_false_and_missing_asr(tmp_path, monkeypatch):
    segs = [
        {"id": 0, "start": 0.0, "end": 1.0, "text": "hello there"},
        {"id": 1, "start": 1.0, "end": 2.5, "text": "second part"},
    ]
    _write_asr(tmp_path, segs)
    calls = _stub_ops(monkeypatch, [{"op": "merge", "ids": [0, 1]}])

    data = segment_fix.fix_segments(tmp_path, use_llm=False)

    assert calls == []
    assert data["fixed"] is False
    assert data["operations_applied"] == 0
    assert data["segments"] == segs

    missing = tmp_path / "missing"
    missing.mkdir()
    with pytest.raises(FileNotFoundError):
        segment_fix.fix_segments(missing)


def test_parse_json_reply_fenced_and_chatty():
    fenced = '```json\n{"operations":[{"op":"merge","ids":[0,1]}]}\n```'
    assert segment_fix._parse_json_reply(fenced) == {"operations": [{"op": "merge", "ids": [0, 1]}]}
    chatty = '好的，结果如下：\n{"operations": []}\n希望有帮助。'
    assert segment_fix._parse_json_reply(chatty) == {"operations": []}
    with pytest.raises(ValueError):
        segment_fix._parse_json_reply("no json here")


def test_asr_split_by_words_keeps_words():
    words = [
        {"s": 0.0, "e": 0.5, "w": "hello "},
        {"s": 0.5, "e": 1.0, "w": "world."},
    ]
    segs = _split_by_words(words, max_sec=11.0, max_chars=110)
    assert len(segs) == 1
    assert segs[0]["words"] == words
    assert segs[0]["text"] == "hello world."


def test_segment_fix_module_importable():
    assert isinstance(json.dumps({"ok": True}), str)
    assert callable(segment_fix.apply_operations)
    assert callable(segment_fix.fix_segments)
    assert callable(segment_fix._chat_ops)
    assert segment_fix.SYSTEM_PROMPT
