from __future__ import annotations

import json
import pathlib

import pytest

import dub
import dubpipe.assemble as assemble_mod
import dubpipe.asr as asr_mod
import dubpipe.covers as covers_mod
import dubpipe.fetch as fetch_mod
import dubpipe.materials as materials_mod
import dubpipe.pipeline as pipeline
import dubpipe.segment_fix as segment_fix_mod
import dubpipe.subtitle as subtitle_mod
import dubpipe.translate as translate_mod
import dubpipe.tts as tts_mod


def _read(path: pathlib.Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def _install_stubs(monkeypatch, tmp_path, *, has_video: bool = True):
    """Replace every heavy pipeline stage with a small offline stub.

    Returns a dict recording the calls we care about (covers wiring).
    """
    records = {
        "select": [],
        "render": [],
        "meta": {
            "source": "source.mp4",
            "media": "source.mp4",
            "title": "Rocket Engine Basics",
            "description": "A short description.",
            "uploader": "Test Channel",
            "duration": 10.0,
            "webpage_url": "https://example.com/watch?v=abc",
            "has_video": has_video,
        },
    }

    def fake_fetch(source, workdir, cookies_from_browser=None, max_height=1080, force=False):
        workdir.mkdir(parents=True, exist_ok=True)
        (workdir / "source.mp4").write_bytes(b"fake media")
        return dict(records["meta"])

    def fake_transcribe(workdir, language=None, model_name=None, force=False):
        return {"language": "en", "segments": [{"id": 0, "start": 0.0, "end": 2.0,
                                                "en": "Hello", "zh": "大家好"}]}

    def fake_fix_segments(workdir, *, force=False, use_llm=True):
        data = {"language": "en", "duration": 2.0, "model": "stub", "fixed": False,
                "operations_applied": 0, "warnings": [],
                "segments": [{"id": 0, "start": 0.0, "end": 2.0, "text": "Hello"}]}
        (workdir / "02_segments.json").write_text(json.dumps(data), encoding="utf-8")
        return data

    def fake_translate(workdir, target="zh", force=False):
        data = {"segments": [{"id": 0, "start": 0.0, "end": 2.0, "en": "Hello", "zh": "大家好"}]}
        (workdir / "03_translate.json").write_text(json.dumps(data), encoding="utf-8")
        return data

    def fake_synthesize(workdir, lang_code=None, emo_alpha=None, force=False, max_segments=None):
        return [{"id": 0, "exists": True, "error": None, "out": str(workdir / "04_tts" / "seg_0000.wav")}]

    def fake_assemble(workdir, bgm=0.45, use_bgm=True, force=False):
        (workdir / "05_mix.wav").write_bytes(b"RIFFfake")
        return workdir / "05_mix.wav"

    def fake_mux(workdir, force=False):
        final = workdir / "final.mp4"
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

    def fake_generate_materials(workdir, cover_time=None, force=False):
        data = {
            "title": "火箭发动机入门",
            "titles": ["火箭发动机入门"],
            "description": "原视频：https://example.com/watch?v=abc",
            "tags": ["中文配音"],
            "bilibili": {"title": "火箭发动机入门",
                         "description": "原视频：https://example.com/watch?v=abc",
                         "tags": ["中文配音"]},
            "douyin": {"title": "火箭发动机入门",
                       "body": "原视频：https://example.com/watch?v=abc",
                       "tags": ["中文配音"]},
            "source_link": "https://example.com/watch?v=abc",
            "copy_sources": [],
        }
        (workdir / "06_materials.json").write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
        return data

    def fake_select(video_path, duration, *, sample_fractions=(0.12, 0.28, 0.45, 0.65, 0.82),
                    workdir=None, ffmpeg="ffmpeg"):
        records["select"].append({
            "video_path": str(video_path),
            "duration": duration,
            "workdir": str(workdir) if workdir is not None else None,
        })
        wd = pathlib.Path(workdir) if workdir is not None else tmp_path
        frame = wd / "cover_frame.png"
        frame.parent.mkdir(parents=True, exist_ok=True)
        frame.write_bytes(b"fake frame png")
        meta = {"frame_time": 2.5, "luminance": 120.0, "sharpness": 30.0}
        return frame, meta

    def fake_render_covers(frame_path, workdir, *, title, ratios=("4:3", "3:4"),
                           theme="tech-grid", badge="中文配音", subtitle=None,
                           focus=(0.5, 0.35), accent=None):
        records["render"].append({
            "frame_path": str(frame_path),
            "workdir": str(workdir),
            "title": title,
            "ratios": tuple(ratios),
            "theme": theme,
            "badge": badge,
        })
        out = []
        sizes = {"4:3": (1200, 900), "3:4": (1200, 1600), "16:9": (1920, 1080), "9:16": (1080, 1920)}
        wd = pathlib.Path(workdir)
        for ratio in ratios:
            p = wd / f"cover_{ratio.replace(':', 'x')}.png"
            p.write_bytes(b"fake cover png")
            w, h = sizes[ratio]
            out.append({
                "ratio": ratio,
                "path": str(p),
                "width": w,
                "height": h,
                "theme": theme,
                "title": title,
                "focus": [0.5, 0.35],
            })
        return out

    monkeypatch.setattr(fetch_mod, "fetch", fake_fetch)
    monkeypatch.setattr(asr_mod, "transcribe", fake_transcribe)
    monkeypatch.setattr(segment_fix_mod, "fix_segments", fake_fix_segments)
    monkeypatch.setattr(translate_mod, "translate", fake_translate)
    monkeypatch.setattr(tts_mod, "synthesize", fake_synthesize)
    monkeypatch.setattr(assemble_mod, "assemble", fake_assemble)
    monkeypatch.setattr(assemble_mod, "mux", fake_mux)
    monkeypatch.setattr(subtitle_mod, "make_subtitles", fake_make_subtitles)
    monkeypatch.setattr(materials_mod, "generate_materials", fake_generate_materials)
    monkeypatch.setattr(covers_mod, "select_cover_frame", fake_select)
    monkeypatch.setattr(covers_mod, "render_covers", fake_render_covers)
    return records


def test_pipeline_passes_theme_and_ratios_and_writes_covers(tmp_path, monkeypatch):
    records = _install_stubs(monkeypatch, tmp_path, has_video=True)
    work_root = tmp_path / "work-root"

    summary = pipeline.run("source.mp4", work_root, cover_theme="warm-card",
                           cover_ratios=("4:3", "3:4"))

    assert len(records["select"]) == 1
    assert len(records["render"]) == 1
    call = records["render"][0]
    assert call["theme"] == "warm-card"
    assert call["ratios"] == ("4:3", "3:4")
    assert call["title"] == "火箭发动机入门"
    assert records["select"][0]["duration"] == 10.0

    workdir = pathlib.Path(summary["workdir"])
    materials_json = _read(workdir / "06_materials.json")
    summary_json = _read(workdir / "summary.json")

    assert len(materials_json["covers"]) == 2
    assert {c["ratio"] for c in materials_json["covers"]} == {"4:3", "3:4"}
    assert {c["theme"] for c in materials_json["covers"]} == {"warm-card"}
    assert materials_json["cover_frames"] == {"frame_time": 2.5, "luminance": 120.0, "sharpness": 30.0}

    assert len(summary_json["covers"]) == 2
    assert summary_json["cover_frames"]["frame_time"] == 2.5
    assert summary_json["cover_warning"] is None

    cover_43 = workdir / "cover_4x3.png"
    assert cover_43.exists()
    assert (workdir / "cover_3x4.png").exists()
    assert materials_json["cover"] in (str(cover_43), "cover_4x3.png")
    assert materials_json["cover"].endswith("cover_4x3.png")
    # legacy static cover.jpg must no longer be produced
    assert not (workdir / "cover.jpg").exists()


def test_pipeline_audio_only_skips_covers(tmp_path, monkeypatch):
    records = _install_stubs(monkeypatch, tmp_path, has_video=False)
    work_root = tmp_path / "work-root"

    summary = pipeline.run("source.mp4", work_root, cover_theme="warm-card",
                           cover_ratios=("4:3", "3:4"))

    assert records["render"] == []
    assert records["select"] == []
    workdir = pathlib.Path(summary["workdir"])
    summary_json = _read(workdir / "summary.json")
    materials_json = _read(workdir / "06_materials.json")

    assert summary_json["covers"] == []
    assert summary_json["cover_warning"]
    assert materials_json["covers"] == []
    assert not (workdir / "cover_4x3.png").exists()
    assert not (workdir / "cover_3x4.png").exists()


def test_cli_rejects_invalid_cover_theme(tmp_path, monkeypatch, capsys):
    called = []
    monkeypatch.setattr(pipeline, "run", lambda *a, **k: called.append((a, k)) or {})

    with pytest.raises(SystemExit) as exc:
        dub.main(["run", "x.mp4", "--work-root", str(tmp_path), "--cover-theme", "neon"])

    assert exc.value.code != 0
    err = capsys.readouterr().err
    for theme in ("editorial-dark", "clean-light", "tech-grid", "warm-card"):
        assert theme in err
    assert called == []


def test_cli_rejects_invalid_cover_ratios(tmp_path, monkeypatch, capsys):
    called = []
    monkeypatch.setattr(pipeline, "run", lambda *a, **k: called.append((a, k)) or {})

    with pytest.raises(SystemExit) as exc:
        dub.main(["run", "x.mp4", "--work-root", str(tmp_path), "--cover-ratios", "4:3,5:4"])

    assert exc.value.code != 0
    err = capsys.readouterr().err
    for ratio in ("4:3", "3:4", "16:9", "9:16"):
        assert ratio in err
    assert called == []


def test_cli_passes_valid_cover_theme_and_ratios(tmp_path, monkeypatch):
    captured = {}

    def fake_run(*args, **kwargs):
        captured["args"] = args
        captured["kwargs"] = kwargs
        return {"workdir": str(tmp_path)}

    monkeypatch.setattr(pipeline, "run", fake_run)

    rc = dub.main([
        "run", "x.mp4", "--work-root", str(tmp_path),
        "--cover-theme", "warm-card", "--cover-ratios", "4:3,3:4",
    ])

    assert rc == 0
    assert captured["kwargs"]["cover_theme"] == "warm-card"
    assert captured["kwargs"]["cover_ratios"] == ("4:3", "3:4")


def test_defaults_cover_theme_and_ratios(tmp_path, monkeypatch):
    captured = {}

    def fake_run(*args, **kwargs):
        captured["kwargs"] = kwargs
        return {"workdir": str(tmp_path)}

    monkeypatch.setattr(pipeline, "run", fake_run)

    assert dub.main(["run", "x.mp4", "--work-root", str(tmp_path)]) == 0
    assert captured["kwargs"]["cover_theme"] == "tech-grid"
    assert captured["kwargs"]["cover_ratios"] == ("4:3", "3:4")
