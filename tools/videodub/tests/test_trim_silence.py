from __future__ import annotations

import json
import pathlib
import wave

import numpy as np
import pytest

from dubpipe import trim
from dubpipe.utils import read_json, write_srt


def _write_wav(path: pathlib.Path, samples: np.ndarray, rate: int = 16000) -> None:
    pcm = (np.clip(samples, -1, 1) * 32767).astype("<i2")
    with wave.open(str(path), "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(rate)
        wav.writeframes(pcm.tobytes())


def _tone(rate: int, seconds: float) -> np.ndarray:
    t = np.arange(int(rate * seconds), dtype=np.float32) / rate
    return 0.5 * np.sin(2 * np.pi * 220.0 * t).astype(np.float32)


def test_detect_internal_silences_with_margin_and_ignores_edges(tmp_path):
    rate = 16000
    silence = lambda seconds: np.zeros(int(rate * seconds), dtype=np.float32)
    # 1s silent intro, speech, 3s gap, speech, 2.5s gap, speech, 1s silent outro
    samples = np.concatenate(
        [
            silence(1.0),
            _tone(rate, 1.5),
            silence(3.0),
            _tone(rate, 1.5),
            silence(2.5),
            _tone(rate, 1.5),
            silence(1.0),
        ]
    )
    voice = tmp_path / "05_dub.wav"
    _write_wav(voice, samples, rate)
    duration = len(samples) / rate
    removals = trim.detect_silences(
        voice, duration, noise_db=-40.0, min_silence=1.0, margin=0.2
    )
    assert len(removals) == 2, removals
    # First gap 2.5..5.5, margin 0.2 -> 2.7..5.3
    assert removals[0] == {"start": 2.7, "end": 5.3}
    # Second gap 7.0..9.5 -> 7.2..9.3
    assert removals[1] == {"start": 7.2, "end": 9.3}
    # With a longer minimum only the first gap remains (2.6 vs 2.1 seconds).
    only_long = trim.detect_silences(
        voice, duration, noise_db=-40.0, min_silence=2.8, margin=0.2
    )
    assert only_long == [removals[0]]


def test_parse_and_remap_srt_shifts_and_drops_removed_cues(tmp_path):
    path = tmp_path / "subs" / "bilingual.srt"
    cues = [
        (0.0, 2.0, "第一句"),
        (2.5, 4.0, "在切口里"),
        (4.5, 6.0, "第二句"),
        (6.5, 9.0, "第三句"),
    ]
    write_srt(path, cues)
    parsed = trim.parse_srt(path.read_text(encoding="utf-8"))
    assert [c["text"] for c in parsed] == [c[2] for c in cues]
    assert parsed[1]["start"] == 2.5 and parsed[1]["end"] == 4.0
    removals = [{"start": 2.5, "end": 4.5}]
    kept = trim.remap_srt(path, removals, duration=6.5)
    assert kept == 3
    out = trim.parse_srt(path.read_text(encoding="utf-8"))
    assert [c["text"] for c in out] == ["第一句", "第二句", "第三句"]
    # 4.5..9.0 shifts left by 2.0s; cue inside the cut collapses and is dropped.
    assert out[1]["start"] == pytest.approx(2.5)
    assert out[1]["end"] == pytest.approx(4.0)
    assert out[2]["start"] == pytest.approx(4.5)
    assert out[2]["end"] == pytest.approx(6.5)
    assert trim.remap_time(2.5, removals) == pytest.approx(2.5)
    assert trim.remap_time(3.0, removals) == pytest.approx(2.5)
    assert trim.remap_time(4.5, removals) == pytest.approx(2.5)
    assert trim.remap_time(9.5, removals) == pytest.approx(7.5)


def test_build_filter_cuts_video_and_audio_together():
    keeps = [(0.0, 2.0), (5.0, 8.0)]
    video = trim.build_filter(keeps, has_video=True)
    assert "[0:v]trim=start=0.000:end=2.000,setpts=PTS-STARTPTS[v0]" in video
    assert "[0:a]atrim=start=5.000:end=8.000,asetpts=PTS-STARTPTS[a1]" in video
    assert "[v0][a0][v1][a1]concat=n=2:v=1:a=1[vout][aout]" in video
    audio = trim.build_filter(keeps, has_video=False)
    assert "[0:v]" not in audio
    assert "[a0][a1]concat=n=2:v=0:a=1[aout]" in audio


def test_trim_media_caches_cut_and_always_remaps_fresh_subs(tmp_path, monkeypatch):
    workdir = tmp_path / "run"
    (workdir / "subs").mkdir(parents=True)
    (workdir / "00_meta.json").write_text(json.dumps({"has_video": True}), encoding="utf-8")
    (workdir / "final_raw.mp4").write_bytes(b"raw")
    _write_wav(
        workdir / "05_dub.wav",
        np.concatenate(
            [
                np.zeros(8000, dtype=np.float32),
                _tone(16000, 1.0),
                np.zeros(48000, dtype=np.float32),
                _tone(16000, 1.0),
                np.zeros(8000, dtype=np.float32),
            ]
        ),
    )
    for name in ("zh.srt", "bilingual.srt", "zh.single.srt"):
        write_srt(
            workdir / "subs" / name,
            [(0.0, 1.5, "A"), (4.0, 5.5, "B")],
        )
    calls = []

    def fake_cut(raw, out, removals, duration, has_video):
        calls.append((removals, duration, has_video))
        out.write_bytes(b"cut")

    monkeypatch.setattr(trim, "ffprobe_duration", lambda path: 6.0)
    monkeypatch.setattr(trim, "cut_media", fake_cut)
    out, info = trim.trim_media(
        workdir, {"has_video": True}, silence_db=-40.0, min_silence=1.0, margin=0.2
    )
    assert out == workdir / "final.mp4"
    assert out.read_bytes() == b"cut"
    assert len(calls) == 1
    assert info["removals"] == [{"start": 1.7, "end": 4.3}]
    assert info["duration"] == pytest.approx(3.4)
    assert read_json(workdir / "07_trim.json")["removals"] == info["removals"]
    remapped = trim.parse_srt((workdir / "subs" / "zh.srt").read_text(encoding="utf-8"))
    assert remapped[1]["start"] == pytest.approx(1.7)
    assert remapped[1]["end"] == pytest.approx(2.9)
    single = trim.parse_srt((workdir / "subs" / "zh.single.srt").read_text(encoding="utf-8"))
    assert single[1]["start"] == pytest.approx(1.7)
    assert single[1]["end"] == pytest.approx(2.9)

    # Fresh subtitles from the next run are remapped again, while the cut is reused.
    for name in ("zh.srt", "bilingual.srt", "zh.single.srt"):
        write_srt(workdir / "subs" / name, [(0.0, 1.5, "A"), (4.0, 5.5, "B")])
    out2, info2 = trim.trim_media(workdir, {"has_video": True}, margin=0.2)
    assert out2 == out and info2 == info
    assert len(calls) == 1, "cached trim must not cut again"
    again = trim.parse_srt((workdir / "subs" / "zh.srt").read_text(encoding="utf-8"))
    assert again[1]["start"] == pytest.approx(1.7)
    again_single = trim.parse_srt((workdir / "subs" / "zh.single.srt").read_text(encoding="utf-8"))
    assert again_single[1]["start"] == pytest.approx(1.7)

    # A changed setting or force recomputes the cut.
    trim.trim_media(workdir, {"has_video": True}, margin=0.2, force=True)
    assert len(calls) == 2


def test_trim_media_without_gaps_copies_raw(tmp_path, monkeypatch):
    workdir = tmp_path / "run"
    (workdir / "subs").mkdir(parents=True)
    (workdir / "final_raw.mp4").write_bytes(b"raw")
    _write_wav(workdir / "05_dub.wav", _tone(16000, 3.0))
    write_srt(workdir / "subs" / "zh.srt", [(0.0, 2.0, "A")])
    monkeypatch.setattr(trim, "ffprobe_duration", lambda path: 3.0)
    monkeypatch.setattr(trim, "cut_media", lambda *a, **k: pytest.fail("no cut expected"))
    out, info = trim.trim_media(workdir, {"has_video": True})
    assert out.read_bytes() == b"raw"
    assert info["removals"] == []
    assert info["removed_seconds"] == 0.0
    assert trim.parse_srt((workdir / "subs" / "zh.srt").read_text(encoding="utf-8"))[0][
        "end"
    ] == 2.0
