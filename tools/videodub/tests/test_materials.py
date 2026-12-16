from __future__ import annotations

import copy
import json
import pathlib

import dubpipe.materials as materials

URL = "https://www.youtube.com/watch?v=abc123"
LONG_TITLE = "这是一个特别长的抖音标题用来验证截断逻辑是否真的会把超过三十个字的部分裁掉再输出"
TAGS_12 = ["中文配音", "科技", "火箭", "发动机", "科普", "知识", "物理", "工程", "制造", "实验", "学习", "视频"]

FIXTURE = {
    "titles": ["候选一", "候选二", "候选三", "候选四", "候选五"],
    "bilibili": {
        "title": "B 站标题",
        "description": "本期讲讲火箭发动机。\n1. 结构\n2. 原理",
        "tags": ["科技", "科普", "机械"],
    },
    "douyin": {
        "title": LONG_TITLE,
        "body": "第一句就要抓人！" * 200,
        "tags": TAGS_12,
    },
    "source_link": URL,
}


def _make_workdir(tmp_path: pathlib.Path, *, webpage_url: str | None = URL, source: str | None = None) -> pathlib.Path:
    work = tmp_path / "work"
    work.mkdir(parents=True, exist_ok=True)
    meta = {
        "title": "How to Build a Rocket Engine in 10 Minutes",
        "description": "A quick walkthrough of rocket engine design and testing.",
        "webpage_url": webpage_url,
        "uploader": "Test Channel",
        "has_video": False,
    }
    if source is not None:
        meta["source"] = source
    (work / "00_meta.json").write_text(json.dumps(meta, ensure_ascii=False), encoding="utf-8")
    translate = {"segments": [{"id": 0, "start": 0.0, "end": 2.0, "en": "Hello", "zh": "大家好"}]}
    (work / "03_translate.json").write_text(json.dumps(translate, ensure_ascii=False), encoding="utf-8")
    return work


def _load(work: pathlib.Path) -> dict:
    return json.loads((work / "06_materials.json").read_text(encoding="utf-8"))


def test_structured_output_and_truncation(tmp_path, monkeypatch):
    work = _make_workdir(tmp_path)
    calls = {"n": 0}

    def fake_chat_json(client, model, system, user):
        calls["n"] += 1
        return copy.deepcopy(FIXTURE)

    monkeypatch.setattr(materials, "_chat_json", fake_chat_json)
    monkeypatch.setattr(materials, "llm_config", lambda: {
        "base_url": "http://127.0.0.1:9/v1", "api_key": "test", "model": "test-model"})

    out = materials.generate_materials(work)
    assert out == _load(work)
    data = _load(work)

    for key in ("titles", "title", "bilibili", "douyin", "tags", "source_link", "copy_sources", "description"):
        assert key in data, key
    assert len(data["titles"]) == 5
    assert data["title"] == data["titles"][0]
    assert data["bilibili"]["title"] == "B 站标题"
    assert set(data["bilibili"]) >= {"title", "description", "tags"}
    assert set(data["douyin"]) >= {"title", "body", "tags"}
    assert data["description"] == data["bilibili"]["description"]

    # truncation and link constraints
    assert len(data["douyin"]["title"]) <= 30
    assert len(data["douyin"]["body"]) <= 1000
    assert f"原视频：{URL}" in data["douyin"]["body"]
    assert f"原视频：{URL}" in data["bilibili"]["description"]
    assert len(data["douyin"]["tags"]) <= 5
    assert data["douyin"]["tags"][:5] == TAGS_12[:5]
    for tag in TAGS_12:
        assert tag in data["tags"]
    assert "原视频：" not in data["douyin"]["title"]

    assert data["source_link"] == URL
    assert data["copy_sources"] and all("skills.sh" in s["url"] for s in data["copy_sources"])
    assert calls["n"] == 1

    # second call reuses cache without calling the LLM
    materials.generate_materials(work)
    assert calls["n"] == 1


def test_llm_failure_fallback(tmp_path, monkeypatch):
    work = _make_workdir(tmp_path)

    def boom(client, model, system, user):
        raise RuntimeError("network down")

    monkeypatch.setattr(materials, "_chat_json", boom)
    monkeypatch.setattr(materials, "llm_config", lambda: {
        "base_url": "http://127.0.0.1:9/v1", "api_key": "test", "model": "test-model"})

    data = materials.generate_materials(work)

    assert data["title"] and len(data["douyin"]["title"]) <= 30
    assert data["douyin"]["title"]
    assert len(data["douyin"]["body"]) <= 1000
    assert f"原视频：{URL}" in data["douyin"]["body"]
    assert data["bilibili"]["description"]
    assert f"原视频：{URL}" in data["bilibili"]["description"]
    assert 0 < len(data["douyin"]["tags"]) <= 5
    assert data["source_link"] == URL
    assert len(data["titles"]) == 5
    assert data["copy_sources"]


def test_source_link_falls_back_to_meta_source(tmp_path, monkeypatch):
    work = _make_workdir(tmp_path, webpage_url=None, source="local_clip.mp4")

    def boom(client, model, system, user):
        raise RuntimeError("offline")

    monkeypatch.setattr(materials, "_chat_json", boom)
    monkeypatch.setattr(materials, "llm_config", lambda: {
        "base_url": "http://127.0.0.1:9/v1", "api_key": "test", "model": "test-model"})

    data = materials.generate_materials(work)
    assert data["source_link"] == "local_clip.mp4"
    assert "原视频：local_clip.mp4" in data["douyin"]["body"]
    assert "原视频：local_clip.mp4" in data["bilibili"]["description"]


def test_prompt_files_exist_and_cite_sources():
    prompt_dir = pathlib.Path(materials.__file__).resolve().parent / "prompts"
    names = ["bilibili_copy.md", "douyin_copy.md", "cover_design.md"]
    contents = []
    for name in names:
        p = prompt_dir / name
        assert p.exists(), name
        text = p.read_text(encoding="utf-8")
        assert text.strip(), name
        contents.append(text)
    joined = "\n".join(contents)
    for keyword in ("skills.sh", "social-content", "youtube-seo", "thumbnail-design"):
        assert keyword in joined, keyword
    for text in contents:
        assert "https://skills.sh/" in text


def test_prompt_sources_list():
    sources = materials.prompt_sources()
    assert len(sources) == 4
    for item in sources:
        assert item.get("name") and item.get("url", "").startswith("https://skills.sh/")
    urls = {item["url"] for item in sources}
    assert any("social-content" in u for u in urls)
    assert any("youtube-seo" in u for u in urls)
    assert any("thumbnail-design" in u for u in urls)
    assert any("description-seo" in u for u in urls)
