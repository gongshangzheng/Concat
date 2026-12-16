"""Orchestration: source -> ASR -> translate -> TTS -> assemble -> subs -> materials -> mux."""
from __future__ import annotations

import hashlib
import pathlib
import re
import time
import urllib.parse

from . import assemble as A
from . import asr as ASR
from . import fetch as F
from . import materials as M
from . import subtitle as S
from . import translate as T
from . import tts as TTS
from .config import DEFAULT_EMO_ALPHA, DEFAULT_LANG, WHISPER_MODEL, WORK
from .utils import read_json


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
        no_materials: bool = False, force: bool = False, force_stage: dict | None = None,
        max_segments: int | None = None, max_height: int = 1080) -> dict:
    work_root = work_root or WORK
    workdir = workdir_for(source, work_root)
    workdir.mkdir(parents=True, exist_ok=True)
    fs = force_stage or {}
    timings = {}

    def step(name, fn):
        t0 = time.time()
        print(f"\n=== [{name}] {workdir.name} ===", flush=True)
        r = fn()
        timings[name] = round(time.time() - t0, 1)
        print(f"=== [{name}] done in {timings[name]}s ===", flush=True)
        return r

    meta = step("fetch", lambda: F.fetch(source, workdir, cookies_from_browser=cookies_from_browser,
                                         max_height=max_height, force=force or fs.get("fetch", False)))
    print(f"[fetch] {meta['title']}  ({meta['duration']:.1f}s, video={meta.get('has_video')})", flush=True)

    asr = step("asr", lambda: ASR.transcribe(workdir, language=src_lang, model_name=asr_model,
                                             force=force or fs.get("asr", False)))
    print(f"[asr] language={asr['language']} segments={len(asr['segments'])}", flush=True)

    tr = step("translate", lambda: T.translate(workdir, force=force or fs.get("translate", False)))

    index = step("tts", lambda: TTS.synthesize(workdir, lang_code=lang, emo_alpha=emo_alpha,
                                               force=force or fs.get("tts", False), max_segments=max_segments))

    def _assemble():
        A.assemble(workdir, bgm=bgm_gain, use_bgm=use_bgm, force=force or fs.get("assemble", False))
        return A.mux(workdir, force=force or fs.get("mux", False))

    final = step("assemble", _assemble)
    subs = step("subtitles", lambda: S.make_subtitles(workdir))
    if burn_sub:
        final = step("burn", lambda: S.burn_subtitles(workdir, pathlib.Path(subs["zh"])))

    mats = {}
    if not no_materials:
        mats = step("materials", lambda: M.generate_materials(workdir, cover_time=cover_time,
                                                              force=force or fs.get("materials", False)))

    summary = {
        "workdir": str(workdir),
        "title": meta["title"],
        "final": str(final),
        "mix": str(workdir / "05_mix.wav"),
        "subtitles": subs,
        "materials": mats,
        "segments": len(index),
        "tts_failed": [i["id"] for i in index if not i.get("exists") or i.get("error")],
        "timings": timings,
    }
    from .utils import write_json
    write_json(workdir / "summary.json", summary)
    print("\n=== DONE ===", flush=True)
    print(f"final     : {summary['final']}", flush=True)
    print(f"subtitles : {subs['zh']} | {subs['bilingual']}", flush=True)
    if mats:
        print(f"cover     : {mats.get('cover','')}", flush=True)
        print(f"title     : {mats.get('title','')}", flush=True)
    print(f"timings   : {timings}", flush=True)
    return summary
