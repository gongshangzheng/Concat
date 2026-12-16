"""IndexTTS-2.5 synthesis worker.

Runs INSIDE the IndexTTS uv environment (has torch / indextts deps):
    uv run --project D:\code\IndexTTS --no-sync python tools/videodub/dubpipe/tts_worker.py job.json

job.json = {
  "indextts_dir": "...", "cfg_path": "...", "model_dir": "...", "use_bf16": true,
  "lang": "ZH", "force": false, "result_path": "...",
  "items": [{"id": 0, "text": "...", "ref": "ref.wav", "emo": "emo.wav"|null,
             "emo_alpha": 1.0, "duration_factor": 1.0, "out": "seg_0000.wav", "overwrite": false}]
}
"""
from __future__ import annotations

import json
import sys
import time
import traceback
import wave
from pathlib import Path


def wav_duration(path: Path) -> float:
    try:
        with wave.open(str(path), "rb") as w:
            return w.getnframes() / float(w.getframerate())
    except Exception:
        return 0.0


def save_result(result_path: Path, results: list):
    result_path.parent.mkdir(parents=True, exist_ok=True)
    result_path.write_text(json.dumps({"results": results}, ensure_ascii=False, indent=2), encoding="utf-8")


def main():
    job_path = Path(sys.argv[1])
    job = json.loads(job_path.read_text(encoding="utf-8"))
    result_path = Path(job["result_path"])
    items = job["items"]

    import torch

    print(f"[tts_worker] torch {torch.__version__} cuda={torch.cuda.is_available()} "
          f"gpu={torch.cuda.get_device_name(0) if torch.cuda.is_available() else 'none'}", flush=True)

    sys.path.insert(0, job["indextts_dir"])
    from indextts.infer_v2_5 import IndexTTS2

    t0 = time.time()
    tts = IndexTTS2(
        cfg_path=job["cfg_path"],
        model_dir=job["model_dir"],
        use_bf16=bool(job.get("use_bf16", True)),
        use_qwen_emo=False,
    )
    print(f"[tts_worker] model loaded in {time.time() - t0:.1f}s", flush=True)

    results = []
    for n, it in enumerate(items, 1):
        out = Path(it["out"])
        out.parent.mkdir(parents=True, exist_ok=True)
        if out.exists() and not job.get("force") and not it.get("overwrite"):
            results.append({"id": it["id"], "out": str(out), "dur": wav_duration(out), "cached": True})
            print(f"[tts_worker] {n}/{len(items)} seg {it['id']} cached ({wav_duration(out):.2f}s)", flush=True)
            save_result(result_path, results)
            continue

        t1 = time.time()
        err = None
        try:
            tts.infer(
                spk_audio_prompt=it["ref"],
                text=it["text"],
                output_path=str(out),
                lang=job.get("lang", "ZH"),
                emo_audio_prompt=it.get("emo") or None,
                emo_alpha=float(it.get("emo_alpha", 1.0)),
                duration_factor=float(it.get("duration_factor", 1.0)),
                verbose=False,
            )
        except Exception as e:  # noqa: BLE001
            err = f"{type(e).__name__}: {e}"
            traceback.print_exc()
        dur = wav_duration(out) if out.exists() else 0.0
        results.append({"id": it["id"], "out": str(out), "dur": dur, "factor": it.get("duration_factor", 1.0),
                        "cached": False, "error": err})
        save_result(result_path, results)
        print(f"[tts_worker] {n}/{len(items)} seg {it['id']} -> {dur:.2f}s "
              f"(gen {time.time() - t1:.1f}s, factor={it.get('duration_factor', 1.0):.2f})"
              + (f" ERROR {err}" if err else ""), flush=True)

    save_result(result_path, results)
    print("[tts_worker] done", flush=True)


if __name__ == "__main__":
    main()
