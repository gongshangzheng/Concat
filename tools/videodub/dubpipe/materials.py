"""Stage 7: dual-platform upload materials (titles / copy / tags / cover)."""
from __future__ import annotations

import json
import pathlib
import re

from .config import FFMPEG, llm_config
from .utils import ffprobe_duration, read_json, run, write_json

PROMPTS_DIR = pathlib.Path(__file__).resolve().parent / "prompts"

PROMPT_SOURCES: list[dict] = [
    {"name": "coreyhaines31/marketingskills@social-content",
     "url": "https://skills.sh/coreyhaines31/marketingskills/social-content"},
    {"name": "illyism/seo-skills@youtube-seo",
     "url": "https://skills.sh/illyism/seo-skills/youtube-seo"},
    {"name": "social-media-skills/skills@thumbnail-design",
     "url": "https://skills.sh/social-media-skills/skills/thumbnail-design"},
    {"name": "thecraighewitt/skills@description-seo",
     "url": "https://skills.sh/thecraighewitt/skills/description-seo"},
]

MATERIALS_PROMPT = """你是中文视频的双平台运营（B 站 + 抖音）。根据视频信息与中文译文，一次产出两平台的结构化投稿文案。
要求：
- titles: 5 个候选标题，口语化、有点击欲但不标题党。
- bilibili: {"title": 标题, "description": 分点简介（每行一条要点，含 3–6 个 #话题# 与单独一行「原视频：<原链接>」）, "tags": 8–12 个短词标签}。
- douyin: {"title": ≤30 字短标题, "body": 首句抓人、≤1000 字、结尾含单独一行「原视频：<原链接>」, "tags": 3–5 个话题标签（最多给 5 个）}。
- source_link: 原视频链接，原样保留。
只输出 JSON：{"titles":[...],"bilibili":{"title":"...","description":"...","tags":[...]},"douyin":{"title":"...","body":"...","tags":[...]},"source_link":"..."}"""

DEFAULT_TAGS = ["中文配音", "译制", "知识分享", "视频搬运", "科技"]


def prompt_sources() -> list[dict]:
    """Community skill principle sources referenced by the copy prompts."""
    return [dict(s) for s in PROMPT_SOURCES]


def _load_prompt(name: str) -> str:
    p = PROMPTS_DIR / name
    try:
        return p.read_text(encoding="utf-8")
    except OSError:
        return ""


def _system_prompt() -> str:
    parts = [MATERIALS_PROMPT]
    for name in ("bilibili_copy.md", "douyin_copy.md", "cover_design.md"):
        txt = _load_prompt(name).strip()
        if txt:
            parts.append(txt)
    return "\n\n".join(parts)


def _chat_json(client, model, system, user):
    resp = client.chat.completions.create(model=model, temperature=0.5,
                                          messages=[{"role": "system", "content": system}, {"role": "user", "content": user}])
    text = (resp.choices[0].message.content or "").strip()
    text = re.sub(r"^```(?:json)?\s*", "", text)
    text = re.sub(r"\s*```$", "", text)
    i, j = text.find("{"), text.rfind("}")
    return json.loads(text[i:j + 1])


def _truncate(text: str, limit: int) -> str:
    text = (text or "").strip()
    return text[:limit] if len(text) > limit else text


def _dedup(items) -> list[str]:
    out: list[str] = []
    seen: set[str] = set()
    for it in items if isinstance(items, (list, tuple)) else []:
        s = str(it).strip().lstrip("#").strip()
        if s and s not in seen:
            seen.add(s)
            out.append(s)
    return out


def _ensure_link(text: str, link_line: str, limit: int | None = None) -> str:
    """Ensure text contains link_line, staying within limit characters when given."""
    text = (text or "").strip()
    if link_line in text:
        if limit is None or len(text) <= limit:
            return text
        rest = text.replace(link_line, "").strip()
        allowed = limit - len(link_line) - 1
        if allowed <= 0:
            return link_line[:limit]
        return rest[:allowed].rstrip() + "\n" + link_line
    if limit is None:
        return f"{text}\n{link_line}" if text else link_line
    allowed = limit - len(link_line) - 1
    if allowed <= 0:
        return link_line[:limit]
    core = text[:allowed].rstrip()
    return f"{core}\n{link_line}" if core else link_line


def _pad_titles(raw, fallbacks: list[str]) -> list[str]:
    titles = [str(t).strip() for t in raw] if isinstance(raw, list) else []
    titles = [t for t in titles if t]
    for t in fallbacks:
        if len(titles) >= 5:
            break
        if t and t not in titles:
            titles.append(t)
    while len(titles) < 5:
        titles.append(titles[0] if titles else "视频")
    return titles[:5]


def _fallback_data(meta: dict, source_link: str) -> dict:
    base_title = str(meta.get("title") or "").strip() or "视频"
    short_title = _truncate(base_title, 30)
    titles = _pad_titles([
        short_title,
        _truncate(f"{short_title}｜中文配音", 30),
        _truncate(f"【中文配音】{base_title}", 30),
        _truncate(f"{short_title} 中字", 30),
        _truncate(f"{short_title}（译制版）", 30),
    ], [short_title])
    desc_src = str(meta.get("description") or "").strip()
    link_line = f"原视频：{source_link}"
    bili_desc = _ensure_link(desc_src or link_line, link_line)
    if not bili_desc:
        bili_desc = link_line
    dy_body = _ensure_link(desc_src or link_line, link_line, limit=1000)
    tags = list(DEFAULT_TAGS[:5])
    return {
        "title": titles[0],
        "titles": titles,
        "description": bili_desc,
        "tags": list(tags),
        "bilibili": {"title": titles[0], "description": bili_desc, "tags": list(tags)},
        "douyin": {"title": short_title, "body": dy_body, "tags": list(tags)},
        "source_link": source_link,
    }


def _normalize(data: dict, meta: dict, source_link: str) -> dict:
    source_link = source_link or str(data.get("source_link") or "").strip()
    link_line = f"原视频：{source_link}"
    base_title = str(meta.get("title") or "").strip() or "视频"
    short_base = _truncate(base_title, 30)

    bili_in = data.get("bilibili") if isinstance(data.get("bilibili"), dict) else {}
    dy_in = data.get("douyin") if isinstance(data.get("douyin"), dict) else {}

    titles = _pad_titles(data.get("titles") or bili_in.get("title") or dy_in.get("title"),
                         [str(bili_in.get("title") or "").strip(), short_base])
    title = titles[0]

    bili_title = str(bili_in.get("title") or title).strip() or title
    bili_desc_raw = str(bili_in.get("description") or data.get("description") or "").strip()
    bili_desc = _ensure_link(bili_desc_raw or str(meta.get("description") or "").strip(), link_line)
    if not bili_desc:
        bili_desc = link_line
    bili_tags = _dedup(bili_in.get("tags") or data.get("tags"))

    dy_title = _truncate(str(dy_in.get("title") or bili_title).strip() or short_base, 30)
    dy_body_raw = str(dy_in.get("body") or dy_in.get("description") or bili_desc_raw
                      or data.get("description") or meta.get("description") or "").strip()
    dy_body = _ensure_link(dy_body_raw, link_line, limit=1000)
    dy_tags_full = _dedup(dy_in.get("tags"))

    all_tags = _dedup(bili_tags + dy_tags_full)

    return {
        "title": title,
        "titles": titles,
        "description": bili_desc,
        "tags": all_tags,
        "bilibili": {"title": bili_title, "description": bili_desc, "tags": bili_tags},
        "douyin": {"title": dy_title, "body": dy_body, "tags": dy_tags_full[:5]},
        "source_link": source_link,
    }


def generate_materials(workdir: pathlib.Path, cover_time: float | None = None, force: bool = False) -> dict:
    out_path = workdir / "06_materials.json"
    cached = read_json(out_path)
    if cached and not force:
        if "douyin" in cached or pathlib.Path(str(cached.get("cover") or "")).exists():
            return cached

    meta = read_json(workdir / "00_meta.json", {}) or {}
    tr = read_json(workdir / "03_translate.json", {}) or {}
    segs = tr.get("segments", [])
    zh_text = "\n".join(s["zh"] for s in segs)[:6000]
    source_link = str(meta.get("webpage_url") or "").strip() or str(meta.get("source") or "").strip()

    user = (f"原标题：{meta.get('title','')}\n原频道：{meta.get('uploader','')}\n原简介：{(meta.get('description') or '')[:1500]}\n"
            f"原链接：{source_link}\n\n中文译文内容：\n{zh_text}")
    try:
        from openai import OpenAI

        cfg = llm_config()
        client = OpenAI(base_url=cfg["base_url"], api_key=cfg["api_key"], timeout=180, max_retries=2)
        raw_data = _chat_json(client, cfg["model"], _system_prompt(), user)
        if not isinstance(raw_data, dict):
            raise ValueError("LLM reply is not a JSON object")
        data = _normalize(raw_data, meta, source_link)
    except Exception as e:  # noqa: BLE001
        print(f"[materials] LLM failed ({e}); using fallback text", flush=True)
        data = _fallback_data(meta, source_link)

    # ---- cover (legacy cover.jpg; replaced in a later task) ----
    cover = None
    title_line = data["title"]
    if meta.get("has_video"):
        dur = float(meta.get("duration") or ffprobe_duration(workdir / meta["media"]))
        t = cover_time if cover_time is not None else max(0.5, min(dur - 0.5, dur * 0.12))
        frame = workdir / "cover_frame.png"
        run([FFMPEG, "-y", "-v", "error", "-ss", f"{t:.2f}", "-i", workdir / meta["media"], "-frames:v", "1", frame])
        cover = _render_cover(frame, title_line, workdir / "cover.jpg")

    out = {
        **data,
        "copy_sources": prompt_sources(),
        "cover": str(cover) if cover else "",
        "cover_time": cover_time,
    }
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
