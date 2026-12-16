"""Stage 3: translate ASR segments with the LLM (OpenAI-compatible gateway)."""
from __future__ import annotations

import json
import re

from openai import OpenAI

from .config import llm_config
from .utils import read_json, write_json

SYSTEM_PROMPT = """你是专业的视频本地化译者，为 B 站中文观众翻译英文字幕并用于中文配音。
翻译要求：
1. 口语化、自然、简洁，像中文 UP 主在说话；不要书面腔，不要逐词硬译。
2. 每条译文要能在原句时长内念完，长度尽量贴近原文信息密度，不扩写、不省略关键信息。
3. 人名、产品名、术语前后一致；首次出现可保留英文原名，其余用通行中文译名。
4. 数字、单位、日期必须准确。
5. 不合并、不拆分条目，逐条对应输入 id。
6. 只输出 JSON，不要解释，不要 markdown 代码块。

输出格式：{"lines":[{"id":0,"zh":"..."},{"id":1,"zh":"..."}]}"""


def _parse_json_reply(text: str):
    text = text.strip()
    text = re.sub(r"^```(?:json)?\s*", "", text)
    text = re.sub(r"\s*```$", "", text)
    for opener, closer in (("{", "}"), ("[", "]")):
        i, j = text.find(opener), text.rfind(closer)
        if i >= 0 and j > i:
            try:
                return json.loads(text[i:j + 1])
            except Exception:
                continue
    raise ValueError(f"no JSON found in LLM reply: {text[:300]}")


def translate(workdir, target: str = "zh", force: bool = False) -> dict:
    out_path = workdir / "03_translate.json"
    cached = read_json(out_path)
    if cached and not force:
        return cached

    asr = read_json(workdir / "02_asr.json")
    meta = read_json(workdir / "00_meta.json", {}) or {}
    segments_data = read_json(workdir / "02_segments.json")
    if segments_data and isinstance(segments_data.get("segments"), list):
        segs = segments_data["segments"]
    else:
        segs = asr["segments"]
    cfg = llm_config()
    client = OpenAI(base_url=cfg["base_url"], api_key=cfg["api_key"], timeout=180, max_retries=2)

    transcript_preview = "\n".join(s["text"] for s in segs[:25])[:1800]
    context = f"视频标题：{meta.get('title','')}\n视频简介：{(meta.get('description') or '')[:800]}\n开头转录：\n{transcript_preview}\n"

    chunk_size = 40
    results: dict[int, str] = {}

    for c0 in range(0, len(segs), chunk_size):
        chunk = segs[c0:c0 + chunk_size]
        prev = [{"id": i, "zh": results[i]} for i in sorted(results) if i >= c0 - 3]
        payload = [{"id": s["id"], "en": s["text"]} for s in chunk]
        user = context + (f"前文已译（保持衔接）：{json.dumps(prev, ensure_ascii=False)}\n" if prev else "") + \
            f"请翻译以下 {len(payload)} 条：\n{json.dumps(payload, ensure_ascii=False)}"
        last_err = None
        for attempt in range(3):
            try:
                resp = client.chat.completions.create(
                    model=cfg["model"],
                    temperature=0.2,
                    messages=[
                        {"role": "system", "content": SYSTEM_PROMPT},
                        {"role": "user", "content": user},
                    ],
                )
                data = _parse_json_reply(resp.choices[0].message.content or "")
                lines = data["lines"] if isinstance(data, dict) else data
                got = {int(x["id"]): str(x["zh"]).strip() for x in lines if "id" in x and "zh" in x}
                missing = [p["id"] for p in payload if p["id"] not in got]
                if not missing:
                    results.update(got)
                    last_err = None
                    break
                # fill missing individually
                for pid in missing:
                    src_txt = next(p["en"] for p in payload if p["id"] == pid)
                    r = client.chat.completions.create(
                        model=cfg["model"], temperature=0.2,
                        messages=[{"role": "system", "content": SYSTEM_PROMPT},
                                  {"role": "user", "content": f"只翻译这一条，输出 {{\"lines\":[{{\"id\":{pid},\"zh\":\"...\"}}]}}：{src_txt}"}],
                    )
                    d2 = _parse_json_reply(r.choices[0].message.content or "")
                    l2 = d2["lines"] if isinstance(d2, dict) else d2
                    got[pid] = str(l2[0]["zh"]).strip()
                results.update(got)
                last_err = None
                break
            except Exception as e:  # noqa: BLE001
                last_err = e
        if last_err is not None:
            raise RuntimeError(f"translation failed for chunk starting id {chunk[0]['id']}: {last_err}")
        print(f"[translate] {min(c0 + chunk_size, len(segs))}/{len(segs)} segments done")

    out_segs = []
    for s in segs:
        out_segs.append({"id": s["id"], "start": s["start"], "end": s["end"], "en": s["text"], "zh": results.get(s["id"], s["text"])})

    data = {"source_language": asr.get("language"), "target_language": target, "segments": out_segs}
    write_json(out_path, data)
    return data
