"""Stage 7: Bilibili upload materials (titles / description / tags / cover)."""
from __future__ import annotations

import json
import pathlib
import re

from .config import FFMPEG, llm_config
from .utils import ffprobe_duration, read_json, run, write_json

MATERIALS_PROMPT = """你是 B 站百万粉科技/知识区 UP 主的运营。根据下面的视频信息（原标题、原简介、中文译文内容），产出一套 B 站投稿物料。
要求：
- titles: 5 个候选标题，每条 ≤ 30 字，口语化、有点击欲但不标题党、可保留英文专有名词，风格可参考“原标题风格%/信息密度/数字/疑问/对比”。
- description: 一段 150–300 字的中文简介，概括内容要点（分点用换行），文末加 3–6 个话题标签行如 #AI# 和一句「本视频为外文内容中文配音版，原视频：<原链接>」。
- tags: 8–12 个 B 站分区标签（短词）。
只输出 JSON：{"titles":[...],"description":"...","tags":[...]}"""


def _chat_json(client, model, system, user):
    resp = client.chat.completions.create(model=model, temperature=0.5,
                                          messages=[{"role": "system", "content": system}, {"role": "user", "content": user}])
    text = (resp.choices[0].message.content or "").strip()
    text = re.sub(r"^```(?:json)?\s*", "", text)
    text = re.sub(r"\s*```$", "", text)
    i, j = text.find("{"), text.rfind("}")
    return json.loads(text[i:j + 1])


def generate_materials(workdir: pathlib.Path, cover_time: float | None = None, force: bool = False) -> dict:
    out_path = workdir / "06_materials.json"
    cached = read_json(out_path)
    if cached and not force and pathlib.Path(cached.get("cover", "")).exists():
        return cached

    from openai import OpenAI

    meta = read_json(workdir / "00_meta.json", {}) or {}
    tr = read_json(workdir / "03_translate.json", {}) or {}
    segs = tr.get("segments", [])
    zh_text = "\n".join(s["zh"] for s in segs)[:6000]
    cfg = llm_config()
    client = OpenAI(base_url=cfg["base_url"], api_key=cfg["api_key"], timeout=180, max_retries=2)
    user = (f"原标题：{meta.get('title','')}\n原频道：{meta.get('uploader','')}\n原简介：{(meta.get('description') or '')[:1500]}\n"
            f"原链接：{meta.get('webpage_url','')}\n\n中文译文内容：\n{zh_text}")
    try:
        data = _chat_json(client, cfg["model"], MATERIALS_PROMPT, user)
    except Exception as e:  # noqa: BLE001
        print(f"[materials] LLM failed ({e}); using fallback text", flush=True)
        data = {"titles": [meta.get("title", "视频")], "description": zh_text[:250], "tags": []}

    # ---- cover ----
    cover = None
    if meta.get("has_video"):
        dur = float(meta.get("duration") or ffprobe_duration(workdir / meta["media"]))
        t = cover_time if cover_time is not None else max(0.5, min(dur - 0.5, dur * 0.12))
        frame = workdir / "cover_frame.png"
        run([FFMPEG, "-y", "-v", "error", "-ss", f"{t:.2f}", "-i", workdir / meta["media"], "-frames:v", "1", frame])
        title_line = (data.get("titles") or [meta.get("title", "")])[0]
        cover = _render_cover(frame, title_line, workdir / "cover.jpg")

    out = {"title": (data.get("titles") or [""])[0], "titles": data.get("titles", []),
           "description": data.get("description", ""), "tags": data.get("tags", []),
           "cover": str(cover) if cover else "", "cover_time": cover_time}
    write_json(out_path, out)
    return out


def _render_cover(frame: pathlib.Path, title: str, out: pathlib.Path) -> pathlib.Path:
    from PIL import Image, ImageDraw, ImageFont

    W, H = 1146, 717
    img = Image.open(frame).convert("RGB")
    # cover-crop to 1146x717
    scale = max(W / img.width, H / img.height)
    img = img.resize((int(img.width * scale + 0.5), int(img.height * scale + 0.5)), Image.LANCZOS)
    left = (img.width - W) // 2
    top = (img.height - H) // 2
    img = img.crop((left, top, left + W, top + H))

    # bottom gradient
    grad = Image.new("L", (1, H), 0)
    for y in range(H):
        if y > H * 0.42:
            grad.putpixel((0, y), int(210 * ((y - H * 0.42) / (H * 0.58)) ** 1.4))
    black = Image.new("RGB", (W, H), (0, 0, 0))
    img = Image.composite(black, img, grad.resize((W, H)))

    draw = ImageDraw.Draw(img)
    font_path = r"C:\Windows\Fonts\msyhbd.ttc"
    # wrap title into 1-2 lines, shrink to fit
    text = title.strip() or "视频"
    for size in (78, 70, 62, 54, 46):
        try:
            font = ImageFont.truetype(font_path, size)
        except Exception:
            font = ImageFont.load_default()
        per = max(6, int((W - 120) / size))
        lines = [text[i:i + per] for i in range(0, len(text), per)][:2]
        if len(text) <= per * 2:
            break
    total_h = len(lines) * int(size * 1.22)
    y0 = H - 54 - total_h
    draw.rectangle([54, y0 - 26, 54 + 132, y0 - 14], fill=(255, 209, 0))
    for i, line in enumerate(lines):
        y = y0 + i * int(size * 1.22)
        draw.text((58, y), line, font=font, fill=(255, 255, 255), stroke_width=max(2, size // 26), stroke_fill=(0, 0, 0))
    # small badge
    try:
        bf = ImageFont.truetype(font_path, 30)
    except Exception:
        bf = font
    badge = "中文配音"
    tw = draw.textlength(badge, font=bf)
    draw.rounded_rectangle([W - 54 - tw - 34, 40, W - 54, 40 + 52], radius=10, fill=(255, 209, 0))
    draw.text((W - 54 - tw - 17, 49), badge, font=bf, fill=(20, 20, 20))

    img.save(out, quality=92)
    return out
