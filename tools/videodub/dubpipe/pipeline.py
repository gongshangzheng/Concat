"""Orchestration: source -> ASR -> fix -> translate -> TTS -> assemble -> subs -> materials -> mux."""
from __future__ import annotations

import hashlib
import json
import pathlib
import re
import time
import urllib.parse

from . import assemble as A
from . import asr as ASR
from . import covers as CV
from . import fetch as F
from . import materials as M
from . import segment_fix as SF
from . import subtitle as S
from . import translate as T
from . import tts as TTS
from .config import (DEFAULT_COVER_RATIOS, DEFAULT_COVER_THEME, DEFAULT_EMO_ALPHA, DEFAULT_LANG,
                     DEFAULT_SUBTITLE_LAYOUT, SUBTITLE_LAYOUTS, WHISPER_MODEL, WORK)
from .utils import read_json, write_json


def workdir_for(source: str, work_root: pathlib.Path) -> pathlib.Path:
    p = pathlib.Path(source)
    if p.exists():
        key = p.stem
    else:
        u = urllib.parse.urlparse(source)
        qs = urllib.parse.parse_qs(u.query)
        key = (qs.get("v") or [u.path.rstrip("/").split("/")[-1] or "video"])[0]
    key = re.sub(r"[^\w\-.]+", "_", key, flags=re.UNICODE)[:60] or hashlib.md5(source.encode()).hexdigest()[:10]
    return work_root / key


def run(source: str, work_root: pathlib.Path | None = None, *, lang: str = DEFAULT_LANG,
        src_lang: str | None = None, asr_model: str = WHISPER_MODEL, emo_alpha: float = DEFAULT_EMO_ALPHA,
        bgm_gain: float = 0.45, use_bgm: bool = True, burn_sub: bool = False,
        cookies_from_browser: str | None = None, cover_time: float | None = None,
        cover_theme: str = DEFAULT_COVER_THEME,
        cover_ratios: tuple[str, ...] | list[str] = DEFAULT_COVER_RATIOS,
        no_materials: bool = False, force: bool = False, force_stage: dict | None = None,
        max_segments: int | None = None, max_height: int = 1080,
        segment_fix: bool = True, work_dir: pathlib.Path | None = None,
        events_path: pathlib.Path | None = None,
        trim_silence: bool = False, silence_db: float = -40.0,
        silence_min: float = 1.0, silence_margin: float = 0.15,
        subtitle_layout: str = DEFAULT_SUBTITLE_LAYOUT) -> dict:
    if subtitle_layout not in SUBTITLE_LAYOUTS:
        raise ValueError(f"invalid subtitle layout {subtitle_layout!r}; valid layouts: {', '.join(SUBTITLE_LAYOUTS)}")
    work_root = work_root or WORK
    workdir = pathlib.Path(work_dir) if work_dir else workdir_for(source, work_root)
    workdir.mkdir(parents=True, exist_ok=True)
    fs = force_stage or {}
    timings = {}
    events = pathlib.Path(events_path) if events_path else None
    if events is not None:
        events.parent.mkdir(parents=True, exist_ok=True)
        events.write_text("", encoding="utf-8")

    def _event(obj: dict) -> None:
        if events is None:
            return
        with open(events, "a", encoding="utf-8") as fh:
            fh.write(json.dumps(obj, ensure_ascii=False) + "\n")
            fh.flush()

    _event({"event": "work", "path": str(workdir.resolve())})

    def step(name, fn):
        t0 = time.time()
        print(f"\n=== [{name}] {workdir.name} ===", flush=True)
        _event({"event": "stage", "name": name, "state": "start"})
        r = fn()
        elapsed = time.time() - t0
        timings[name] = round(elapsed, 1)
        _event({"event": "stage", "name": name, "state": "done", "seconds": round(elapsed, 3)})
        print(f"=== [{name}] done in {timings[name]}s ===", flush=True)
        return r

    meta = step("fetch", lambda: F.fetch(source, workdir, cookies_from_browser=cookies_from_browser,
                                         max_height=max_height, force=force or fs.get("fetch", False)))
    print(f"[fetch] {meta['title']}  ({meta['duration']:.1f}s, video={meta.get('has_video')})", flush=True)

    asr = step("asr", lambda: ASR.transcribe(workdir, language=src_lang, model_name=asr_model,
                                             force=force or fs.get("asr", False)))
    print(f"[asr] language={asr['language']} segments={len(asr['segments'])}", flush=True)

    fix = step("fix", lambda: SF.fix_segments(workdir, force=force or fs.get("fix", False),
                                             use_llm=segment_fix))
    print(f"[fix] segments={len(fix.get('segments', []))} fixed={fix.get('fixed')} "
          f"operations_applied={fix.get('operations_applied')} "
          f"warnings={len(fix.get('warnings', []))}", flush=True)

    tr = step("translate", lambda: T.translate(workdir, force=force or fs.get("translate", False)))

    index = step("tts", lambda: TTS.synthesize(workdir, lang_code=lang, emo_alpha=emo_alpha,
                                               force=force or fs.get("tts", False), max_segments=max_segments))

    trim_marker = workdir / "07_trim.json"

    def _assemble():
        A.assemble(workdir, bgm=bgm_gain, use_bgm=use_bgm, force=force or fs.get("assemble", False))
        mux_force = force or fs.get("mux", False)
        raw_name = None
        if trim_silence:
            raw_name = "final_raw.mp4" if meta.get("has_video") else "final_raw.mp3"
        elif trim_marker.exists():
            # Switching trimming off after a trimmed run: rebuild the final
            # from the mix so a stale trimmed file is not kept as raw.
            mux_force = True
        if raw_name is None:
            out = A.mux(workdir, force=mux_force)
        else:
            out = A.mux(workdir, force=mux_force, output_name=raw_name)
        if not trim_silence and trim_marker.exists():
            trim_marker.unlink(missing_ok=True)
        return out

    final = step("assemble", _assemble)
    subs = step("subtitles", lambda: S.make_subtitles(workdir))
    trim_info = None
    if trim_silence:
        from . import trim as TR
        final, trim_info = step(
            "trim",
            lambda: TR.trim_media(
                workdir, meta,
                silence_db=silence_db, min_silence=silence_min, margin=silence_margin,
                force=force or fs.get("trim", False),
            ),
        )
    if burn_sub:
        burn_cues = pathlib.Path(subs.get("single") or subs["zh"])
        final = step(
            "burn",
            lambda: S.burn_subtitles(workdir, burn_cues, layout=subtitle_layout),
        )

    mats = {}
    covers_info: list[dict] = []
    cover_frames: dict = {}
    cover_warning: str | None = None
    if not no_materials:
        mats = step("materials", lambda: M.generate_materials(workdir, cover_time=cover_time,
                                                              force=force or fs.get("materials", False)))

        def _covers():
            nonlocal mats, covers_info, cover_frames, cover_warning
            mats_path = workdir / "06_materials.json"
            mat_data = read_json(mats_path, {}) or (mats if isinstance(mats, dict) else {})
            title = str(mat_data.get("title") or meta.get("title") or "").strip() or "视频"
            if not meta.get("has_video"):
                cover_warning = "source has no video track; skipping cover rendering"
                print(f"[covers] warning: {cover_warning}", flush=True)
                covers_info = []
                cover_frames = {}
                return []
            media_path = workdir / meta["media"]
            duration = float(meta.get("duration") or 0.0)
            frame_path, frame_meta = CV.select_cover_frame(media_path, duration, workdir=workdir)
            cover_frames = dict(frame_meta or {})
            results = CV.render_covers(frame_path, workdir, title=title,
                                       ratios=tuple(cover_ratios), theme=cover_theme)
            covers_info = list(results or [])
            return covers_info

        step("covers", _covers)

        mats_path = workdir / "06_materials.json"
        mat_out = read_json(mats_path, {}) or (mats if isinstance(mats, dict) else {})
        mat_out["covers"] = covers_info
        mat_out["cover_frames"] = cover_frames
        cover_43 = workdir / "cover_4x3.png"
        mat_out["cover"] = str(cover_43) if cover_43.exists() else ""
        write_json(mats_path, mat_out)
        mats = mat_out

    summary_covers = [dict(c) for c in covers_info]
    failed = [i["id"] for i in index if not i.get("exists") or i.get("error")]
    summary = {
        "workdir": str(workdir),
        "title": meta["title"],
        "final": str(final),
        "mix": str(workdir / "05_mix.wav"),
        "subtitles": subs,
        "subtitle_layout": subtitle_layout,
        "materials": mats,
        "covers": summary_covers,
        "cover_frames": cover_frames,
        "cover_warning": cover_warning,
        "segments": len(index),
        "tts_failed": failed,
        "segment_fix": {
            "fixed": fix.get("fixed"),
            "operations_applied": fix.get("operations_applied"),
            "warnings": list(fix.get("warnings") or []),
            "segments": len(fix.get("segments") or []),
        },
        "timings": timings,
    }
    if trim_info is not None:
        summary["trim"] = {
            key: value for key, value in trim_info.items() if key != "removals"
        }
        summary["trim"]["segments"] = len(trim_info.get("removals") or [])
        summary["trim"]["file"] = str(workdir / "07_trim.json")
    write_json(workdir / "summary.json", summary)
    if failed:
        msg = "TTS failed for segments: " + ",".join(map(str, failed))
        print(f"[tts] ERROR: {msg}", flush=True)
        raise RuntimeError(msg)
    _event({"event": "done", "path": str(pathlib.Path(final).resolve())})
    print("\n=== DONE ===", flush=True)
    print(f"final     : {summary['final']}", flush=True)
    print(f"subtitles : {subs['zh']} | {subs['bilingual']}", flush=True)
    if mats:
        print(f"cover     : {mats.get('cover','')}", flush=True)
        print(f"title     : {mats.get('title','')}", flush=True)
    if cover_warning:
        print(f"warning   : {cover_warning}", flush=True)
    print(f"timings   : {timings}", flush=True)
    return summary
