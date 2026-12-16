"""Stage 2.5: LLM-assisted review of ASR segments (merge fragments / split long ones)."""
from __future__ import annotations

import json
import pathlib
import re

from openai import OpenAI

from .config import llm_config
from .utils import read_json, write_json

SYSTEM_PROMPT = """你是视频字幕/配音的分段校对器。输入是一个 JSON 数组，每项为 {"id","start","end","text"}。
你的任务只在明确需要时给出以下两类操作，不要为了改而改：
1. merge：合并相邻整数 id 的碎段或半句话（ids 必须是从小到大连续的整数，合并后时长不超过 12 秒且文本不超过 110 字符）。
2. split：把过长或断在从句中间的一段按原文拆成 2–3 段（parts 去掉空白后拼接必须等于原段去空白文本，只切分、不改字）。
除此之外不要输出任何操作。只输出 JSON，不要解释，不要 markdown 代码块。
输出格式：{"operations":[{"op":"merge","ids":[1,2]},{"op":"split","id":3,"parts":["...","..."]}]}
没有问题时输出：{"operations":[]}"""

MAX_MERGE_SECONDS = 12.0
MAX_MERGE_CHARS = 110


def _parse_json_reply(text: str):
    text = (text or "").strip()
    text = re.sub(r"^```(?:json)?\s*", "", text)
    text = re.sub(r"\s*```$", "", text)
    i, j = text.find("{"), text.rfind("}")
    if i >= 0 and j > i:
        return json.loads(text[i:j + 1])
    raise ValueError(f"no JSON found in LLM reply: {text[:300]}")


def _chat_ops(segments: list[dict]) -> list[dict]:
    cfg = llm_config()
    client = OpenAI(base_url=cfg["base_url"], api_key=cfg["api_key"], timeout=120, max_retries=1)
    payload = [{"id": s["id"], "start": s["start"], "end": s["end"], "text": s["text"]} for s in segments]
    user = (
        "请审阅以下 ASR 分段，按需给出 merge/split 操作；没有问题时输出 {\"operations\":[]}。\n"
        + json.dumps(payload, ensure_ascii=False)
    )
    resp = client.chat.completions.create(
        model=cfg["model"],
        temperature=0.1,
        messages=[
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": user},
        ],
    )
    data = _parse_json_reply(resp.choices[0].message.content or "")
    if not isinstance(data, dict) or not isinstance(data.get("operations"), list):
        raise ValueError("LLM reply missing operations list")
    return data["operations"]


def _squash(text: str) -> str:
    return re.sub(r"\s+", "", text or "")


def apply_operations(segments: list[dict], operations) -> tuple[list[dict], list[str], int]:
    """Validate and apply merge/split ops; invalid ops are ignored with a warning."""
    warnings: list[str] = []
    items: list[tuple[int, dict]] = []
    for idx, s in enumerate(segments):
        sid = s.get("id", idx)
        try:
            sid = int(sid)
        except Exception:
            sid = idx
        items.append((sid, s))
    order = [sid for sid, _ in items]
    by_id = {sid: s for sid, s in items}

    if not isinstance(operations, list):
        operations = []

    taken: set[int] = set()
    merges: dict[int, dict] = {}
    splits: dict[int, list[dict]] = {}
    applied = 0

    for op in operations:
        if not isinstance(op, dict):
            warnings.append(f"invalid operation ignored: {op!r}")
            continue
        kind = op.get("op")
        if kind == "merge":
            ids = op.get("ids")
            if (not isinstance(ids, list) or len(ids) < 2
                    or not all(isinstance(i, int) and not isinstance(i, bool) for i in ids)):
                warnings.append(f"merge {ids!r} ignored: ids must be a list of >=2 integers")
                continue
            if any(ids[k + 1] != ids[k] + 1 for k in range(len(ids) - 1)):
                warnings.append(f"merge {ids!r} ignored: ids not consecutive ascending")
                continue
            if any(i not in by_id for i in ids):
                warnings.append(f"merge {ids!r} ignored: id not found")
                continue
            if any(i in taken for i in ids):
                warnings.append(f"merge {ids!r} ignored: overlaps accepted operation")
                continue
            first, last = by_id[ids[0]], by_id[ids[-1]]
            if float(last["end"]) - float(first["start"]) > MAX_MERGE_SECONDS:
                warnings.append(f"merge {ids!r} ignored: duration > {MAX_MERGE_SECONDS:g}s")
                continue
            texts = [str(by_id[i]["text"]) for i in ids]
            merged_text = " ".join(texts)
            if len(merged_text) > MAX_MERGE_CHARS:
                warnings.append(f"merge {ids!r} ignored: text length > {MAX_MERGE_CHARS}")
                continue
            taken.update(ids)
            merges[ids[0]] = {
                "ids": list(ids),
                "start": float(first["start"]),
                "end": float(last["end"]),
                "text": merged_text,
            }
            applied += 1
        elif kind == "split":
            sid = op.get("id")
            parts = op.get("parts")
            if not isinstance(sid, int) or isinstance(sid, bool) or sid not in by_id:
                warnings.append(f"split {sid!r} ignored: id not found")
                continue
            if sid in taken:
                warnings.append(f"split {sid!r} ignored: overlaps accepted operation")
                continue
            if (not isinstance(parts, list) or len(parts) < 2
                    or not all(isinstance(p, str) and p.strip() != "" for p in parts)):
                warnings.append(f"split {sid!r} ignored: parts must be >=2 non-empty strings")
                continue
            seg = by_id[sid]
            orig_squash = _squash(str(seg.get("text", "")))
            if _squash("".join(parts)) != orig_squash:
                warnings.append(f"split {sid!r} ignored: parts do not match original text")
                continue
            total_len = len(orig_squash)
            if total_len <= 0:
                warnings.append(f"split {sid!r} ignored: empty text")
                continue
            # Character offsets (in squashed original text) of each internal boundary.
            offsets: list[int] = []
            acc = 0
            for p in parts[:-1]:
                acc += len(_squash(p))
                offsets.append(acc)

            start = float(seg["start"])
            end = float(seg["end"])
            words = seg.get("words") or []
            if words:
                word_bounds: dict[int, float] = {}
                wacc = 0
                for w in words:
                    wacc += len(_squash(str(w.get("w", ""))))
                    if wacc > 0:
                        word_bounds[wacc] = float(w.get("e", 0.0))
                if any(off not in word_bounds for off in offsets):
                    warnings.append(f"split {sid!r} ignored: boundary not on word boundary")
                    continue
                bounds = [word_bounds[off] for off in offsets]
            else:
                span = max(end - start, 0.0)
                bounds = [start + span * off / total_len for off in offsets]

            if any(b < start + 0.05 for b in bounds):
                warnings.append(f"split {sid!r} ignored: boundary too early")
                continue
            if any(bounds[k + 1] <= bounds[k] for k in range(len(bounds) - 1)):
                warnings.append(f"split {sid!r} ignored: boundaries not increasing")
                continue
            if any(b >= end for b in bounds):
                warnings.append(f"split {sid!r} ignored: boundary past segment end")
                continue

            edges = [start] + bounds + [end]
            sub = [
                {"start": edges[k], "end": edges[k + 1], "text": p}
                for k, p in enumerate(parts)
            ]
            if any(not (x["start"] < x["end"]) for x in sub):
                warnings.append(f"split {sid!r} ignored: non-positive sub-segment duration")
                continue
            taken.add(sid)
            splits[sid] = sub
            applied += 1
        else:
            warnings.append(f"unknown operation ignored: {kind!r}")
            continue

    skip: set[int] = set()
    for sid, info in merges.items():
        skip.update(info["ids"][1:])

    out: list[dict] = []
    for sid in order:
        if sid in skip:
            continue
        if sid in merges:
            m = merges[sid]
            out.append({"id": len(out), "start": round(float(m["start"]), 3),
                        "end": round(float(m["end"]), 3), "text": m["text"]})
            continue
        if sid in splits:
            for sub in splits[sid]:
                out.append({"id": len(out), "start": round(float(sub["start"]), 3),
                            "end": round(float(sub["end"]), 3), "text": sub["text"]})
            continue
        seg = by_id[sid]
        out.append({"id": len(out), "start": round(float(seg["start"]), 3),
                    "end": round(float(seg["end"]), 3), "text": str(seg.get("text", ""))})
    return out, warnings, applied


def fix_segments(workdir, *, force: bool = False, use_llm: bool = True) -> dict:
    workdir = pathlib.Path(workdir)
    out_path = workdir / "02_segments.json"
    if out_path.exists() and not force:
        cached = read_json(out_path)
        if cached:
            return cached
    if not (workdir / "02_asr.json").exists():
        raise FileNotFoundError("02_asr.json not found")
    asr = read_json(workdir / "02_asr.json")
    if not asr:
        raise FileNotFoundError("02_asr.json not found")

    base: list[dict] = []
    for i, s in enumerate(asr.get("segments", [])):
        seg = {
            "id": int(s.get("id", i)),
            "start": float(s["start"]),
            "end": float(s["end"]),
            "text": str(s.get("text", "")),
        }
        if s.get("words"):
            seg["words"] = s["words"]
        base.append(seg)

    llm_error: str | None = None
    operations: list[dict] = []
    if use_llm:
        try:
            operations = _chat_ops(base)
            if not isinstance(operations, list):
                raise ValueError("LLM reply operations is not a list")
        except Exception as e:  # noqa: BLE001
            operations = []
            llm_error = str(e)

    new_segs, warnings, applied = apply_operations(base, operations)
    if llm_error:
        warnings.insert(0, f"LLM 调用失败，保留原分段: {llm_error}")
        applied = 0
    fixed = bool(applied > 0 and llm_error is None)

    data = {
        "language": asr.get("language"),
        "duration": asr.get("duration"),
        "model": asr.get("model"),
        "fixed": fixed,
        "operations_applied": applied,
        "warnings": warnings,
        "segments": new_segs,
    }
    write_json(out_path, data)
    print(f"[segment_fix] fixed={fixed} operations={applied} warnings={len(warnings)}")
    for w in warnings:
        print(f"[segment_fix] warning: {w}")
    return data
