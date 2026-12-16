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

ROOT = pathlib.Path(__file__).resolve().parent.parent


def _read(path: pathlib.Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def _install_stubs(monkeypatch, tmp_path, *, tts_failed: bool = False):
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
        return {"language": "en", "segments": [{"id": 0, "start": 0.0, "end": 1.0,
                                                "en": "Hello", "zh": "大家好"}]}

    def fake_fix_segments(workdir, *, force=False, use_llm=True):
        data = {"language": "en", "duration": 1.0, "model": "stub", "fixed": False,
                "operations_applied": 0, "warnings": [],
                "segments": [{"id": 0, "start": 0.0, "end": 1.0, "text": "Hello"}]}
        (workdir / "02_segments.json").write_text(json.dumps(data), encoding="utf-8")
        return data

    def fake_translate(workdir, target="zh", force=False):
        data = {"segments": [{"id": 0, "start": 0.0, "end": 1.0, "en": "Hello", "zh": "大家好"}]}
        (workdir / "03_translate.json").write_text(json.dumps(data), encoding="utf-8")
        return data

    def fake_synthesize(workdir, lang_code=None, emo_alpha=None, force=False, max_segments=None):
        if tts_failed:
            return [
                {"id": 0, "exists": False, "error": "boom", "start": 0.0, "end": 1.0,
                 "zh": "x", "out": str(workdir / "04_tts" / "seg_0000.wav")},
                {"id": 1, "exists": True, "error": None, "start": 1.0, "end": 2.0,
                 "zh": "好", "out": str(workdir / "04_tts" / "seg_0001.wav")},
            ]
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
        zh.write_text("1\n00:00:00,000 --> 00:00:01,000\n大家好\n", encoding="utf-8")
        bi.write_text("1\n00:00:00,000 --> 00:00:01,000\nHello\n大家好\n", encoding="utf-8")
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
        wd = pathlib.Path(workdir) if workdir is not None else tmp_path
        frame = wd / "cover_frame.png"
        frame.parent.mkdir(parents=True, exist_ok=True)
        frame.write_bytes(b"fake frame png")
        return frame, {"frame_time": 2.5, "luminance": 120.0, "sharpness": 30.0}

    def fake_render_covers(frame_path, workdir, *, title, ratios=("4:3", "3:4"),
                           theme="tech-grid", badge="中文配音", subtitle=None,
                           focus=(0.5, 0.35), accent=None):
        out = []
        sizes = {"4:3": (1200, 900), "3:4": (1200, 1600), "16:9": (1920, 1080), "9:16": (1080, 1920)}
        wd = pathlib.Path(workdir)
        for ratio in ratios:
            p = wd / f"cover_{ratio.replace(':', 'x')}.png"
            p.write_bytes(b"fake cover png")
            w, h = sizes[ratio]
            out.append({"ratio": ratio, "path": str(p), "width": w, "height": h,
                        "theme": theme, "title": title, "focus": [0.5, 0.35]})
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


def test_tts_failure_raises_after_writing_diagnostic_summary(tmp_path, monkeypatch):
    _install_stubs(monkeypatch, tmp_path, tts_failed=True)
    work_root = tmp_path / "work-root"

    with pytest.raises(RuntimeError) as exc:
        pipeline.run("source.mp4", work_root)

    assert "0" in str(exc.value)
    workdir = work_root / "source.mp4"
    summary = _read(workdir / "summary.json")
    assert summary["tts_failed"] == [0]
    # diagnostic products are still written before failing
    assert (workdir / "final.mp4").exists()
    assert (workdir / "subs" / "zh.srt").exists()
    assert (workdir / "06_materials.json").exists()
    assert (workdir / "cover_4x3.png").exists()


def test_dub_main_returns_nonzero_on_tts_failure(tmp_path, monkeypatch, capsys):
    _install_stubs(monkeypatch, tmp_path, tts_failed=True)

    rc = dub.main(["run", "source.mp4", "--work-root", str(tmp_path / "work-root")])

    assert rc == 1
    captured = capsys.readouterr()
    assert "0" in (captured.err + captured.out)
    workdir = tmp_path / "work-root" / "source.mp4"
    assert _read(workdir / "summary.json")["tts_failed"] == [0]


def test_normal_path_has_empty_tts_failed(tmp_path, monkeypatch):
    _install_stubs(monkeypatch, tmp_path, tts_failed=False)
    work_root = tmp_path / "work-root"

    summary = pipeline.run("source.mp4", work_root)

    assert summary["tts_failed"] == []
    assert _read(pathlib.Path(summary["workdir"]) / "summary.json")["tts_failed"] == []


def test_readme_contract():
    text = (ROOT / "README.md").read_text(encoding="utf-8")
    for name in ("final.mp4", "final.mp3", "subs/zh.srt", "subs/bilingual.srt",
                 "05_mix.wav", "04_tts/seg_*.wav", "06_materials.json",
                 "cover_4x3.png", "cover_3x4.png", "publish.json", "summary.json",
                 "export-bundle", "uv sync"):
        assert name in text, f"README missing {name}"
    for theme in ("editorial-dark", "clean-light", "tech-grid", "warm-card"):
        assert theme in text, f"README missing theme {theme}"
    for env in ("INDEXTTS_DIR", "INDEXTTS_CKPT", "VDUB_WORK", "VDUB_WHISPER_DIR",
                "VDUB_ASR_MODEL", "VDUB_ASR_DEVICE", "VDUB_LLM_BASE_URL",
                "VDUB_LLM_API_KEY", "VDUB_LLM_MODEL"):
        assert env in text, f"README missing env {env}"


def test_gitignore_contract():
    text = (ROOT / ".gitignore").read_text(encoding="utf-8")
    assert "work/" in text
    assert ".venv/" in text
