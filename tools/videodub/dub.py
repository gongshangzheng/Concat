#!/usr/bin/env python
"""videodub CLI. Run with:  uv run dub.py run <url|local file> [options]"""
from __future__ import annotations

import argparse
import json
import pathlib
import sys

from dubpipe import bundle, covers, pipeline
from dubpipe.config import (COVER_THEME_CHOICES, DEFAULT_COVER_RATIOS, DEFAULT_COVER_THEME,
                            DEFAULT_EMO_ALPHA, DEFAULT_LANG, DEFAULT_SUBTITLE_LAYOUT,
                            SUBTITLE_LAYOUTS, WORK, WHISPER_MODEL)


def main(argv=None):
    ap = argparse.ArgumentParser(prog="dub", description="Translate a video/audio into Chinese with a cloned voice (IndexTTS-2.5).")
    sub = ap.add_subparsers(dest="cmd", required=True)

    r = sub.add_parser("run", help="run the full pipeline on a URL or local file")
    r.add_argument("source", help="YouTube/Bilibili URL or local video/audio path")
    r.add_argument("--work-root", default=str(WORK), help="output root (default: ./work)")
    r.add_argument("--work-dir", default=None, help="explicit work directory (overrides <work-root>/<key>)")
    r.add_argument("--events", default=None, help="write machine-readable JSONL stage events to this file")
    r.add_argument("--lang", default=DEFAULT_LANG, help="IndexTTS target language code (ZH/EN/JA/ES/AR)")
    r.add_argument("--src-lang", default=None, help="force source language for ASR (e.g. en); default auto")
    r.add_argument("--asr-model", default=WHISPER_MODEL, help="faster-whisper model name")
    r.add_argument("--emo-alpha", type=float, default=DEFAULT_EMO_ALPHA, help="emotion prompt strength 0..1")
    r.add_argument("--bgm-gain", type=float, default=0.45, help="background music gain 0..1")
    r.add_argument("--no-bgm", action="store_true", help="skip Demucs separation, voice only")
    r.add_argument("--burn-sub", action="store_true", help="burn Chinese subtitles into the video")
    r.add_argument("--subtitle-layout", default=DEFAULT_SUBTITLE_LAYOUT,
                   help=f"burned subtitle layout: {', '.join(SUBTITLE_LAYOUTS)} (default: {DEFAULT_SUBTITLE_LAYOUT})")
    r.add_argument("--cookies-from-browser", default=None, help="yt-dlp cookies, e.g. chrome / edge")
    r.add_argument("--cover-time", type=float, default=None, help="seconds of frame used for cover")
    r.add_argument("--cover-theme", default=DEFAULT_COVER_THEME,
                   help=f"cover theme: {', '.join(COVER_THEME_CHOICES)} (default: {DEFAULT_COVER_THEME})")
    r.add_argument("--cover-ratios", default=",".join(DEFAULT_COVER_RATIOS),
                   help=f"comma-separated cover ratios: {', '.join(covers.COVER_RATIOS)} (default: {','.join(DEFAULT_COVER_RATIOS)})")
    r.add_argument("--no-materials", action="store_true", help="skip title/description/cover generation")
    r.add_argument("--max-segments", type=int, default=None, help="only synthesize the first N segments")
    r.add_argument("--max-height", type=int, default=1080, help="max download height")
    r.add_argument("--no-segment-fix", action="store_true", help="skip the LLM segment repair stage (fix)")
    r.add_argument("--trim-silence", action="store_true",
                   help="cut long internal silences from the voice track and remap subtitles")
    r.add_argument("--silence-db", type=float, default=-40.0, help="voice-track silence threshold in dBFS (default: -40)")
    r.add_argument("--silence-min", type=float, default=1.0, help="minimum silence seconds to cut (default: 1.0)")
    r.add_argument("--silence-margin", type=float, default=0.15, help="seconds kept around each cut (default: 0.15)")
    r.add_argument("--force", action="store_true", help="ignore all caches")
    r.add_argument("--force-stage", default="", help="comma list of stages to redo: fetch,asr,fix,translate,tts,assemble,mux,trim,materials")

    b = sub.add_parser("export-bundle", help="write publish.json for the ego-browser publish handoff")
    b.add_argument("workdir", help="work directory produced by `run`")
    d = sub.add_parser("doctor", help="check external dependencies and configuration")
    d.add_argument("--json", action="store_true", help="print the report as JSON")
    a = ap.parse_args(argv)

    if a.cmd == "doctor":
        from dubpipe import doctor
        data = doctor.report()
        if a.json:
            print(json.dumps(data, ensure_ascii=False, indent=2))
        else:
            print(doctor.format_text(data))
        return 0

    if a.cmd == "export-bundle":
        try:
            out = bundle.export_bundle(pathlib.Path(a.workdir))
        except KeyboardInterrupt:
            return 130
        except (FileNotFoundError, ValueError, OSError) as e:
            print(f"ERROR: {e}", file=sys.stderr)
            return 1
        print(f"publish.json written: {out}")
        return 0

    if a.cover_theme not in COVER_THEME_CHOICES:
        ap.error(f"invalid --cover-theme {a.cover_theme!r}; valid themes: {', '.join(COVER_THEME_CHOICES)}")
    if a.subtitle_layout not in SUBTITLE_LAYOUTS:
        ap.error(f"invalid --subtitle-layout {a.subtitle_layout!r}; valid layouts: {', '.join(SUBTITLE_LAYOUTS)}")
    cover_ratios = tuple(s.strip() for s in a.cover_ratios.split(",") if s.strip())
    if not cover_ratios:
        ap.error(f"invalid --cover-ratios {a.cover_ratios!r}; valid ratios: {', '.join(covers.COVER_RATIOS)}")
    for ratio in cover_ratios:
        if ratio not in covers.COVER_RATIOS:
            ap.error(f"invalid --cover-ratios value {ratio!r}; valid ratios: {', '.join(covers.COVER_RATIOS)}")

    fs = {s.strip(): True for s in a.force_stage.split(",") if s.strip()}
    if a.trim_silence:
        if not -80.0 <= a.silence_db <= 0.0:
            ap.error(f"invalid --silence-db {a.silence_db!r}; must be between -80 and 0 dBFS")
        if not 0.1 <= a.silence_min <= 60.0:
            ap.error(f"invalid --silence-min {a.silence_min!r}; must be between 0.1 and 60 seconds")
        if not 0.0 <= a.silence_margin <= 5.0:
            ap.error(f"invalid --silence-margin {a.silence_margin!r}; must be between 0 and 5 seconds")
    try:
        pipeline.run(
            a.source, pathlib.Path(a.work_root),
            lang=a.lang, src_lang=a.src_lang, asr_model=a.asr_model, emo_alpha=a.emo_alpha,
            bgm_gain=a.bgm_gain, use_bgm=not a.no_bgm, burn_sub=a.burn_sub,
            cookies_from_browser=a.cookies_from_browser, cover_time=a.cover_time,
            cover_theme=a.cover_theme, cover_ratios=cover_ratios,
            no_materials=a.no_materials, force=a.force, force_stage=fs,
            max_segments=a.max_segments, max_height=a.max_height,
            segment_fix=not a.no_segment_fix,
            work_dir=pathlib.Path(a.work_dir) if a.work_dir else None,
            events_path=pathlib.Path(a.events) if a.events else None,
            trim_silence=a.trim_silence, silence_db=a.silence_db,
            silence_min=a.silence_min, silence_margin=a.silence_margin,
            subtitle_layout=a.subtitle_layout,
        )
    except KeyboardInterrupt:
        return 130
    except Exception as e:  # noqa: BLE001
        print(f"ERROR: {e}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
