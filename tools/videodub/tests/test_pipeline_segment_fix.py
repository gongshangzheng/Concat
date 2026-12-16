from __future__ import annotations

import json
import pathlib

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


def _install_stubs(monkeypatch, tmp_path, *, order=None, fix_calls=None, translate_seen=None):
    order = order if order is not None else []
    fix_calls = fix_calls if fix_calls is not None else []
    translate_seen = translate_seen if translate_seen is not None else []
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
        order.append("fetch")
        workdir.mkdir(parents=True, exist_ok=True)
        (workdir / "source.mp4").write_bytes(b"fake media")
        return dict(meta)

    def fake_transcribe(workdir, language=None, model_name=None, force=False):
        order.append("asr")
        write_json(workdir / "02_asr.json", {
            "language": "en", "duration": 10.0, "model": "stub",
            "segments": [
                {"id": 0, "start": 0.0, "end": 2.0, "text": "Hello"},
                {"id": 1, "start": 2.0, "end": 4.0, "text": "world"},
            ],
        })
        return read_json(workdir / "02_asr.json")

    def fake_fix_segments(workdir, *, force=False, use_llm=True):
        order.append("fix")
        fix_calls.append({"force": force, "use_llm": use_llm})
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
        order.append("translate")
        segs_doc = read_json(workdir / "02_segments.json")
        segs = segs_doc["segments"] if segs_doc else read_json(workdir / "02_asr.json")["segments"]
        translate_seen.extend(segs)
        data = {"segments": [{"id": s["id"], "start": s["start"], "end": s["end"],
                              "en": s["text"], "zh": s["text"]} for s in segs]}
        (workdir / "03_translate.json").write_text(json.dumps(data), encoding="utf-8")
        return data

    def fake_synthesize(workdir, lang_code=None, emo_alpha=None, force=False, max_segments=None):
        order.append("tts")
        return [{"id": 0, "exists": True, "error": None, "out": str(workdir / "04_tts" / "seg_0000.wav")}]

    def fake_assemble(workdir, bgm=0.45, use_bgm=True, force=False):
        order.append("assemble")
        (workdir / "05_mix.wav").write_bytes(b"RIFFfake")
        return workdir / "05_mix.wav"

    def fake_mux(workdir, force=False):
        order.append("mux")
        final = workdir / "final.mp4"
        final.write_bytes(b"fake mp4")
        return final

    def fake_make_subtitles(workdir):
        order.append("subtitles")
        subs = workdir / "subs"
        subs.mkdir(parents=True, exist_ok=True)
        zh = subs / "zh.srt"
        bi = subs / "bilingual.srt"
        zh.write_text("1\n00:00:00,000 --> 00:00:02,000\n大家好\n", encoding="utf-8")
        bi.write_text("1\n00:00:00,000 --> 00:00:02,000\nHello\n大家好\n", encoding="utf-8")
        return {"zh": str(zh), "bilingual": str(bi)}

    def fake_generate_materials(workdir, cover_time=None, force=False):
        order.append("materials")
        return {"title": "t", "covers": [], "cover_frames": {}}

    monkeypatch.setattr(fetch_mod, "fetch", fake_fetch)
    monkeypatch.setattr(asr_mod, "transcribe", fake_transcribe)
    monkeypatch.setattr(segment_fix_mod, "fix_segments", fake_fix_segments)
    monkeypatch.setattr(translate_mod, "translate", fake_translate)
    monkeypatch.setattr(tts_mod, "synthesize", fake_synthesize)
    monkeypatch.setattr(assemble_mod, "assemble", fake_assemble)
    monkeypatch.setattr(assemble_mod, "mux", fake_mux)
    monkeypatch.setattr(subtitle_mod, "make_subtitles", fake_make_subtitles)
    monkeypatch.setattr(materials_mod, "generate_materials", fake_generate_materials)


def test_pipeline_runs_fix_between_asr_and_translate(tmp_path, monkeypatch):
    order, fix_calls, seen = [], [], []
    _install_stubs(monkeypatch, tmp_path, order=order, fix_calls=fix_calls, translate_seen=seen)

    summary = pipeline.run("source.mp4", tmp_path / "work-root", no_materials=True)

    assert order[:4] == ["fetch", "asr", "fix", "translate"]
    assert fix_calls == [{"force": False, "use_llm": True}]
    assert "fix" in summary["timings"]
    assert summary["segment_fix"]["segments"] == 2
    assert summary["segment_fix"]["fixed"] is False
    assert len(seen) == 2


def test_pipeline_applies_merge_and_translate_reads_segments(tmp_path, monkeypatch):
    order, seen = [], []
    real_fix_segments = segment_fix_mod.fix_segments
    _install_stubs(monkeypatch, tmp_path, order=order, translate_seen=seen)
    monkeypatch.setattr(segment_fix_mod, "fix_segments", real_fix_segments)

    def fake_chat_ops(segments):
        order.append("fix-llm")
        return [{"op": "merge", "ids": [0, 1]}]

    monkeypatch.setattr(segment_fix_mod, "_chat_ops", fake_chat_ops)

    summary = pipeline.run("source.mp4", tmp_path / "work-root", no_materials=True)

    assert order[:4] == ["fetch", "asr", "fix-llm", "translate"]
    workdir = pathlib.Path(summary["workdir"])
    segs_doc = read_json(workdir / "02_segments.json")
    assert segs_doc["fixed"] is True
    assert segs_doc["operations_applied"] == 1
    assert segs_doc["segments"] == [{"id": 0, "start": 0.0, "end": 4.0, "text": "Hello world"}]
    # translate stage consumed 02_segments.json, not 02_asr.json
    assert seen == segs_doc["segments"]
    assert summary["segment_fix"] == {"fixed": True, "operations_applied": 1,
                                      "warnings": [], "segments": 1}


def test_pipeline_segment_fix_false_passes_use_llm_false(tmp_path, monkeypatch):
    fix_calls = []
    _install_stubs(monkeypatch, tmp_path, fix_calls=fix_calls)

    pipeline.run("source.mp4", tmp_path / "work-root", no_materials=True, segment_fix=False)

    assert fix_calls == [{"force": False, "use_llm": False}]


def test_pipeline_force_stage_fix_passes_force(tmp_path, monkeypatch):
    fix_calls = []
    _install_stubs(monkeypatch, tmp_path, fix_calls=fix_calls)

    pipeline.run("source.mp4", tmp_path / "work-root", no_materials=True,
                 force_stage={"fix": True})

    assert fix_calls == [{"force": True, "use_llm": True}]


def test_translate_prefers_segments_json(tmp_path, monkeypatch):
    write_json(tmp_path / "02_asr.json", {
        "language": "en", "duration": 10.0, "model": "stub",
        "segments": [{"id": 0, "start": 0.0, "end": 10.0, "text": "Hello world"}],
    })
    write_json(tmp_path / "02_segments.json", {
        "language": "en", "duration": 10.0, "model": "stub", "fixed": True,
        "operations_applied": 1, "warnings": [],
        "segments": [
            {"id": 0, "start": 0.0, "end": 2.0, "text": "Hello"},
            {"id": 1, "start": 2.0, "end": 4.0, "text": "world"},
        ],
    })

    prompts = []

    class FakeCompletions:
        def create(self, *, model, temperature, messages):
            user = messages[-1]["content"]
            prompts.append(user)
            payload = json.loads(user[user.index("["):])
            lines = [{"id": p["id"], "zh": f"zh:{p['en']}"} for p in payload]
            content = json.dumps({"lines": lines}, ensure_ascii=False)
            return type("Resp", (), {
                "choices": [type("Choice", (), {
                    "message": type("Msg", (), {"content": content})()
                })()]
            })()

    class FakeClient:
        def __init__(self, **kwargs):
            self.chat = type("Chat", (), {"completions": FakeCompletions()})()

    monkeypatch.setattr(translate_mod, "OpenAI", FakeClient)
    monkeypatch.setattr(translate_mod, "llm_config",
                        lambda: {"base_url": "http://x/v1", "api_key": "k", "model": "m"})

    data = translate_mod.translate(tmp_path)

    assert [s["en"] for s in data["segments"]] == ["Hello", "world"]
    assert [s["zh"] for s in data["segments"]] == ["zh:Hello", "zh:world"]
    assert [s["start"] for s in data["segments"]] == [0.0, 2.0]
    assert data["source_language"] == "en"
    assert len(prompts) == 1
    assert '"Hello"' in prompts[0] and '"world"' in prompts[0]


def test_translate_falls_back_to_asr_json(tmp_path, monkeypatch):
    write_json(tmp_path / "02_asr.json", {
        "language": "en", "duration": 10.0, "model": "stub",
        "segments": [{"id": 0, "start": 0.0, "end": 1.0, "text": "Hello"}],
    })

    class FakeCompletions:
        def create(self, *, model, temperature, messages):
            content = json.dumps({"lines": [{"id": 0, "zh": "你好"}]})
            return type("Resp", (), {
                "choices": [type("Choice", (), {
                    "message": type("Msg", (), {"content": content})()
                })()]
            })()

    class FakeClient:
        def __init__(self, **kwargs):
            self.chat = type("Chat", (), {"completions": FakeCompletions()})()

    monkeypatch.setattr(translate_mod, "OpenAI", FakeClient)
    monkeypatch.setattr(translate_mod, "llm_config",
                        lambda: {"base_url": "http://x/v1", "api_key": "k", "model": "m"})

    data = translate_mod.translate(tmp_path)

    assert data["segments"] == [{"id": 0, "start": 0.0, "end": 1.0,
                                 "en": "Hello", "zh": "你好"}]


def test_cli_no_segment_fix_flag(tmp_path, monkeypatch):
    captured = {}

    def fake_run(*args, **kwargs):
        captured["kwargs"] = kwargs
        return {"workdir": str(tmp_path)}

    monkeypatch.setattr(pipeline, "run", fake_run)

    assert dub.main(["run", "x.mp4", "--work-root", str(tmp_path)]) == 0
    assert captured["kwargs"]["segment_fix"] is True

    assert dub.main(["run", "x.mp4", "--work-root", str(tmp_path), "--no-segment-fix"]) == 0
    assert captured["kwargs"]["segment_fix"] is False


def test_cli_force_stage_fix_is_passed_through(tmp_path, monkeypatch):
    captured = {}

    def fake_run(*args, **kwargs):
        captured["kwargs"] = kwargs
        return {"workdir": str(tmp_path)}

    monkeypatch.setattr(pipeline, "run", fake_run)

    assert dub.main(["run", "x.mp4", "--work-root", str(tmp_path),
                     "--force-stage", "fix"]) == 0
    assert captured["kwargs"]["force_stage"] == {"fix": True}
