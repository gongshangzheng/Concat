"""Stage 4: per-segment voice-cloned TTS via IndexTTS-2.5 (subprocess in IndexTTS env)."""
from __future__ import annotations

import pathlib

import numpy as np
import soundfile as sf

from .config import (DEFAULT_EMO_ALPHA, DEFAULT_LANG, FFMPEG, INDEXTTS_CKPT, INDEXTTS_DIR,
                     MAX_REF_SECONDS, ROOT, UV)
from .utils import read_json, run, write_json

WORKER = pathlib.Path(__file__).resolve().parent / "tts_worker.py"


def _build_reference(wav16k_path: pathlib.Path, segments: list, out_path: pathlib.Path,
                     min_sec: float = 10.0, max_sec: float = MAX_REF_SECONDS) -> pathlib.Path:
    """Concatenate the cleanest early speech into a speaker prompt wav (16k mono)."""
    if out_path.exists():
        return out_path
    data, sr = sf.read(str(wav16k_path), dtype="float32")
    if data.ndim > 1:
        data = data[:, 0]
    # prefer segments of decent length, in chronological order, until >= min_sec
    picked, total = [], 0.0
    for s in segments:
        d = s["end"] - s["start"]
        if d < 1.2:
            continue
        picked.append(s)
        total += d
        if total >= min_sec:
            break
    if not picked and segments:
        picked = segments[:2]
    chunks = []
    for s in picked:
        a, b = int(s["start"] * sr), int(min(s["end"], s["start"] + max_sec) * sr)
        chunks.append(data[a:b])
        chunks.append(np.zeros(int(0.12 * sr), dtype=np.float32))
    ref = np.concatenate(chunks) if chunks else data[: int(max_sec * sr)]
    ref = ref[: int(max_sec * sr)]
    sf.write(str(out_path), ref, sr, subtype="PCM_16")
    return out_path


def _write_emo_clip(wav16k_path: pathlib.Path, seg: dict, out_path: pathlib.Path) -> pathlib.Path | None:
    dur = seg["end"] - seg["start"]
    if dur < 0.45:
        return None
    data, sr = sf.read(str(wav16k_path), dtype="float32")
    if data.ndim > 1:
        data = data[:, 0]
    a = int(max(0.0, seg["start"] - 0.03) * sr)
    b = int(min(len(data) / sr, seg["end"] + 0.05) * sr)
    clip = data[a:b]
    if len(clip) < int(0.35 * sr):
        return None
    out_path.parent.mkdir(parents=True, exist_ok=True)
    sf.write(str(out_path), clip, sr, subtype="PCM_16")
    return out_path


def _run_worker(job: dict, log_path: pathlib.Path):
    for p in (job["result_path"],):
        pathlib.Path(p).unlink(missing_ok=True)
    cmd = [UV, "run", "--project", str(INDEXTTS_DIR), "--no-sync", "python", str(WORKER), job["_job_path"]]
    print(f"[tts] launching IndexTTS worker ({len(job['items'])} items) ...", flush=True)
    p = run(cmd, cwd=INDEXTTS_DIR, check=False, capture=False)
    if p.returncode != 0:
        raise RuntimeError(f"IndexTTS worker failed with code {p.returncode}")
    res = read_json(job["result_path"])
    if res is None:
        raise RuntimeError("IndexTTS worker produced no result file")
    return {r["id"]: r for r in res["results"]}


def synthesize(workdir: pathlib.Path, lang_code: str = DEFAULT_LANG, emo_alpha: float = DEFAULT_EMO_ALPHA,
               force: bool = False, max_segments: int | None = None) -> list[dict]:
    tr = read_json(workdir / "03_translate.json")
    if tr is None:
        raise RuntimeError("03_translate.json missing; run translate stage first")
    segs = tr["segments"]
    if max_segments:
        segs = segs[:max_segments]

    tts_dir = workdir / "04_tts"
    emo_dir = tts_dir / "emo"
    tts_dir.mkdir(parents=True, exist_ok=True)

    # fast path: everything already synthesized for exactly these segments
    cached = read_json(tts_dir / "index.json")
    if cached and not force and len(cached) == len(segs):
        same = all(c.get("id") == s["id"] and c.get("zh") == s["zh"] and c.get("exists")
                   and pathlib.Path(c.get("out", "")).exists() for c, s in zip(cached, segs))
        if same:
            print(f"[tts] {len(segs)} segments already synthesized, reusing cache", flush=True)
            return cached

    wav16k = workdir / "01_audio16k.wav"
    ref = _build_reference(wav16k, read_json(workdir / "02_asr.json")["segments"], tts_dir / "ref.wav")

    base_items = []
    for s in segs:
        emo = _write_emo_clip(wav16k, s, emo_dir / f"seg_{s['id']:04d}.wav")
        base_items.append({
            "id": s["id"],
            "text": s["zh"],
            "ref": str(ref),
            "emo": str(emo) if emo else None,
            "emo_alpha": emo_alpha,
            "duration_factor": 1.0,
            "out": str(tts_dir / f"seg_{s['id']:04d}.wav"),
            "slot": round(s["end"] - s["start"], 3),
        })

    def make_job(items, tag):
        jp = tts_dir / f"job_{tag}.json"
        job = {
            "_job_path": str(jp),
            "indextts_dir": str(INDEXTTS_DIR),
            "cfg_path": str(INDEXTTS_CKPT / "config.yaml"),
            "model_dir": str(INDEXTTS_CKPT),
            "use_bf16": True,
            "lang": lang_code,
            "force": force,
            "result_path": str(tts_dir / f"result_{tag}.json"),
            "items": items,
        }
        write_json(jp, job)
        return job

    # pass 1: natural speed
    res1 = _run_worker(make_job(base_items, "pass1"), tts_dir)

    # pass 2: speed up segments that overrun their slot
    retry = []
    for it in base_items:
        r = res1.get(it["id"], {})
        dur = r.get("dur") or 0.0
        slot = it["slot"]
        if dur <= 0:
            continue
        if dur > slot * 1.03 and slot > 0.4:
            factor = max(0.72, min(1.0, slot / dur * 0.97))
            if factor < 0.985:
                it2 = dict(it, duration_factor=round(factor, 3), overwrite=True)
                retry.append(it2)
    if retry:
        print(f"[tts] pass 2: re-synthesizing {len(retry)} overlong segments with speed-up", flush=True)
        _run_worker(make_job(retry, "pass2"), tts_dir)
        # worker skipped non-forced existing files; merge results
        res2 = read_json(tts_dir / "result_pass2.json") or {"results": []}
        for r in res2["results"]:
            res1[r["id"]] = r

    index = []
    for it in base_items:
        r = res1.get(it["id"], {})
        out = pathlib.Path(it["out"])
        index.append({
            "id": it["id"],
            "start": next(s["start"] for s in segs if s["id"] == it["id"]),
            "end": next(s["end"] for s in segs if s["id"] == it["id"]),
            "zh": it["text"],
            "out": it["out"],
            "dur": r.get("dur") or 0.0,
            "factor": r.get("factor", 1.0),
            "error": r.get("error"),
            "exists": out.exists(),
        })
    write_json(tts_dir / "index.json", index)
    bad = [i for i in index if not i["exists"] or i["error"]]
    if bad:
        print(f"[tts] WARNING: {len(bad)} segments failed or missing: {[b['id'] for b in bad][:10]}", flush=True)
    return index
