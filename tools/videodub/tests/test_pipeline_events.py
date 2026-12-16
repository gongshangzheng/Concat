from __future__ import annotations

import json
import pathlib

import pytest

import dub
import dubpipe.assemble as assemble_mod
import dubpipe.asr as asr_mod
import dubpipe.fetch as fetch_mod
import dubpipe.materials as materials_mod
import dubpipe.pipeline as pipeline
import dubpipe.segment_fix as segment_fix_mod
import dubpipe.subtitle as subtitle_mod
import dubpipe.translate as translate_mod
import dubpipe.tts as tts_mod
from dubpipe.utils import read_json, write_json


def _install_stubs(monkeypatch):
    meta = {
        "source": "source.mp4",
        "media": "source.mp4",
        "title": "Rocket Engine Basics",
        "description": "A short description.",
        "uploader": "Test Channel",
        "duration": 10.0,
        "webpage_url": "https://example.com/watch?v=abc",
        "has_video": True,
    }

    def fake_fetch(source, workdir, cookies_from_browser=None, max_height=1080, force=False):
        workdir.mkdir(parents=True, exist_ok=True)
        (workdir / "source.mp4").write_bytes(b"fake media")
        return dict(meta)

    def fake_transcribe(workdir, language=None, model_name=None, force=False):
        write_json(workdir / "02_asr.json", {
            "language": "en", "duration": 10.0, "model": "stub",
            "segments": [
                {"id": 0, "start": 0.0, "end": 2.0, "text": "Hello"},
                {"id": 1, "start": 2.0, "end": 4.0, "text": "world"},
            ],
        })
        return read_json(workdir / "02_asr.json")

    def fake_fix_segments(workdir, *, force=False, use_llm=True):
        data = read_json(workdir / "02_segments.json")
        if not data:
            asr = read_json(workdir / "02_asr.json") or {"language": "en", "duration": 0.0,
                                                         "model": "stub", "segments": []}
            data = {"language": asr.get("language"), "duration": asr.get("duration"),
                    "model": asr.get("model"), "fixed": False, "operations_applied": 0,
                    "warnings": [], "segments": asr.get("segments", [])}
            write_json(workdir / "02_segments.json", data)
        return data

    def fake_translate(workdir, target="zh", force=False):
        segs_doc = read_json(workdir / "02_segments.json")
        segs = segs_doc["segments"] if segs_doc else read_json(workdir / "02_asr.json")["segments"]
        data = {"segments": [{"id": s["id"], "start": s["start"], "end": s["end"],
                              "en": s["text"], "zh": s["text"]} for s in segs]}
        (workdir / "03_translate.json").write_text(json.dumps(data), encoding="utf-8")
        return data

    def fake_synthesize(workdir, lang_code=None, emo_alpha=None, force=False, max_segments=None):
        return [{"id": 0, "exists": True, "error": None, "out": str(workdir / "04_tts" / "seg_0000.wav")}]

    def fake_assemble(workdir, bgm=0.45, use_bgm=True, force=False):
        (workdir / "05_mix.wav").write_bytes(b"RIFFfake")
        return workdir / "05_mix.wav"

    def fake_mux(workdir, force=False, output_name=None):
        final = workdir / (output_name or "final.mp4")
        final.write_bytes(b"fake mp4")
        return final

    def fake_make_subtitles(workdir):
        subs = workdir / "subs"
        subs.mkdir(parents=True, exist_ok=True)
        zh = subs / "zh.srt"
        bi = subs / "bilingual.srt"
        zh.write_text("1\n00:00:00,000 --> 00:00:02,000\n大家好\n", encoding="utf-8")
        bi.write_text("1\n00:00:00,000 --> 00:00:02,000\nHello\n大家好\n", encoding="utf-8")
        return {"zh": str(zh), "bilingual": str(bi)}

    monkeypatch.setattr(fetch_mod, "fetch", fake_fetch)
    monkeypatch.setattr(asr_mod, "transcribe", fake_transcribe)
    monkeypatch.setattr(segment_fix_mod, "fix_segments", fake_fix_segments)
    monkeypatch.setattr(translate_mod, "translate", fake_translate)
    monkeypatch.setattr(tts_mod, "synthesize", fake_synthesize)
    monkeypatch.setattr(assemble_mod, "assemble", fake_assemble)
    monkeypatch.setattr(assemble_mod, "mux", fake_mux)
    monkeypatch.setattr(subtitle_mod, "make_subtitles", fake_make_subtitles)


def _read_events(path: pathlib.Path) -> list[dict]:
    lines = path.read_text(encoding="utf-8").splitlines()
    return [json.loads(line) for line in lines if line.strip()]


def test_cli_work_dir_and_events_passed_through(tmp_path, monkeypatch):
    captured = {}

    def fake_run(*args, **kwargs):
        captured["args"] = args
        captured["kwargs"] = kwargs
        return {"workdir": str(tmp_path)}

    monkeypatch.setattr(pipeline, "run", fake_run)

    work_dir = tmp_path / "explicit-work"
    events = tmp_path / "events" / "run.jsonl"
    assert dub.main(["run", "x.mp4", "--work-root", str(tmp_path),
                     "--work-dir", str(work_dir), "--events", str(events)]) == 0
    assert captured["kwargs"]["work_dir"] == work_dir
    assert captured["kwargs"]["events_path"] == events

    captured.clear()
    assert dub.main(["run", "x.mp4", "--work-root", str(tmp_path)]) == 0
    assert captured["kwargs"]["work_dir"] is None
    assert captured["kwargs"]["events_path"] is None


def test_events_work_first_stage_pairs_done_last(tmp_path, monkeypatch):
    _install_stubs(monkeypatch)
    work_dir = tmp_path / "custom" / "work"
    events = tmp_path / "events.jsonl"
    events.write_text("stale\n", encoding="utf-8")

    summary = pipeline.run("source.mp4", tmp_path / "work-root", no_materials=True,
                           work_dir=work_dir, events_path=events)

    assert pathlib.Path(summary["workdir"]) == work_dir
    assert (work_dir / "summary.json").exists()
    rows = _read_events(events)
    assert rows[0] == {"event": "work", "path": str(work_dir.resolve())}
    assert rows[-1] == {"event": "done",
                        "path": str(pathlib.Path(summary["final"]).resolve())}

    stages = rows[1:-1]
    expected = ["fetch", "asr", "fix", "translate", "tts", "assemble", "subtitles"]
    names = [r["name"] for r in stages if r["event"] == "stage"]
    assert names == [s for s in expected for _ in ("start", "done")]
    for i in range(0, len(stages), 2):
        start, done = stages[i], stages[i + 1]
        assert start["event"] == "stage" and start["state"] == "start"
        assert done["event"] == "stage" and done["state"] == "done"
        assert done["name"] == start["name"]
        assert isinstance(done["seconds"], float) and done["seconds"] >= 0.0
    # stage done lines occur only after the previous stage's done
    assert [r for r in rows if r["event"] == "done"] == [rows[-1]]


def test_events_tts_failed_omits_done(tmp_path, monkeypatch):
    _install_stubs(monkeypatch)
    monkeypatch.setattr(tts_mod, "synthesize", lambda *a, **k: [
        {"id": 0, "exists": False, "error": "boom", "out": ""}
    ])
    work_dir = tmp_path / "work"
    events = tmp_path / "events.jsonl"

    try:
        pipeline.run("source.mp4", tmp_path / "work-root", no_materials=True,
                     work_dir=work_dir, events_path=events)
    except RuntimeError:
        pass
    else:
        raise AssertionError("expected RuntimeError for tts_failed")

    rows = _read_events(events)
    assert rows[0]["event"] == "work"
    assert any(r.get("name") == "tts" and r.get("state") == "done" for r in rows)
    assert all(r["event"] != "done" for r in rows)


def test_no_events_path_creates_no_event_file(tmp_path, monkeypatch):
    _install_stubs(monkeypatch)
    work_root = tmp_path / "work-root"

    pipeline.run("source.mp4", work_root, no_materials=True)

    files = [p for p in tmp_path.rglob("*") if p.is_file()]
    assert not [p for p in files if p.suffix == ".jsonl" or "events" in p.name]
    assert (work_root / "source.mp4" / "summary.json").exists()


def test_trim_stage_runs_after_subtitles_and_summarizes(tmp_path, monkeypatch):
    import dubpipe.trim as trim_mod

    _install_stubs(monkeypatch)
    seen = {}

    def fake_trim(workdir, meta, *, silence_db=-40.0, min_silence=1.0, margin=0.15, force=False):
        assert (workdir / "final_raw.mp4").exists(), "mux must write the raw file"
        seen["params"] = (silence_db, min_silence, margin, force)
        out = workdir / "final.mp4"
        out.write_bytes(b"trimmed")
        info = {
            "version": 1,
            "removals": [{"start": 2.0, "end": 4.0}],
            "original_duration": 10.0,
            "duration": 8.0,
            "removed_seconds": 2.0,
            "silence_db": silence_db,
            "silence_min": min_silence,
            "margin": margin,
        }
        write_json(workdir / "07_trim.json", info)
        return out, info

    monkeypatch.setattr(trim_mod, "trim_media", fake_trim)
    work_dir = tmp_path / "work"
    events = tmp_path / "events.jsonl"
    summary = pipeline.run(
        "source.mp4", tmp_path / "work-root",
        no_materials=True, work_dir=work_dir, events_path=events,
        trim_silence=True, silence_db=-38.0, silence_min=1.5, silence_margin=0.2,
    )
    rows = _read_events(events)
    names = [r["name"] for r in rows if r["event"] == "stage" and r["state"] == "start"]
    assert names == ["fetch", "asr", "fix", "translate", "tts", "assemble", "subtitles", "trim"]
    assert rows[-1]["event"] == "done"
    assert pathlib.Path(rows[-1]["path"]).name == "final.mp4"
    assert seen["params"] == (-38.0, 1.5, 0.2, False)
    assert summary["final"] == str(work_dir / "final.mp4")
    assert summary["trim"]["segments"] == 1
    assert summary["trim"]["removed_seconds"] == 2.0
    assert summary["trim"]["silence_min"] == 1.5
    assert summary["trim"]["file"].endswith("07_trim.json")
    assert (work_dir / "final.mp4").read_bytes() == b"trimmed"


def test_pipeline_burns_single_line_cues_with_selected_layout(tmp_path, monkeypatch):
    _install_stubs(monkeypatch)
    seen = {}

    def fake_make_subtitles(workdir):
        subs = workdir / "subs"
        subs.mkdir(parents=True, exist_ok=True)
        zh = subs / "zh.srt"
        bi = subs / "bilingual.srt"
        single = subs / "zh.single.srt"
        zh.write_text("1\n00:00:00,000 --> 00:00:02,000\n大家好\n", encoding="utf-8")
        bi.write_text("1\n00:00:00,000 --> 00:00:02,000\nHello\n大家好\n", encoding="utf-8")
        single.write_text("1\n00:00:00,000 --> 00:00:02,000\n大家好\n", encoding="utf-8")
        return {"zh": str(zh), "bilingual": str(bi), "single": str(single)}

    def fake_burn(workdir, srt, *, layout="overlay"):
        seen["srt"] = pathlib.Path(srt)
        seen["layout"] = layout
        out = workdir / "final_subbed.mp4"
        out.write_bytes(b"burnt")
        return out

    monkeypatch.setattr(subtitle_mod, "make_subtitles", fake_make_subtitles)
    monkeypatch.setattr(subtitle_mod, "burn_subtitles", fake_burn)
    work_dir = tmp_path / "work"
    summary = pipeline.run(
        "source.mp4", tmp_path / "work-root", no_materials=True,
        burn_sub=True, subtitle_layout="bar", work_dir=work_dir,
    )
    assert seen["srt"] == work_dir / "subs" / "zh.single.srt"
    assert seen["layout"] == "bar"
    assert summary["subtitle_layout"] == "bar"
    assert summary["final"] == str(work_dir / "final_subbed.mp4")
    with pytest.raises(ValueError):
        pipeline.run("source.mp4", tmp_path / "work-root", no_materials=True,
                     subtitle_layout="side")
    with pytest.raises(SystemExit):
        dub.main(["run", "source.mp4", "--subtitle-layout", "side"])
