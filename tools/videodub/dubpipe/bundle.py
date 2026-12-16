"""Stage 8: export a publish bundle (publish.json) for the ego-browser publish handoff."""
from __future__ import annotations

import pathlib

from .utils import read_json, write_json

MAX_TAGS = 5


def export_bundle(workdir) -> pathlib.Path:
    """Write <workdir>/publish.json and return its path.

    Only relative file names are recorded (the ego-browser validate_bundle
    convention). Raises FileNotFoundError naming the missing file when the
    materials, final media, or either cover are absent.
    """
    workdir = pathlib.Path(workdir)

    materials_path = workdir / "06_materials.json"
    if not materials_path.is_file():
        raise FileNotFoundError(f"missing materials file: {materials_path}")

    video_name = None
    summary = read_json(workdir / "summary.json", {}) or {}
    declared = summary.get("final") if isinstance(summary, dict) else None
    if isinstance(declared, str) and declared:
        name = pathlib.Path(declared).name
        if name and (workdir / name).is_file():
            video_name = name
    if video_name is None:
        for candidate in ("final.mp4", "final.mp3"):
            if (workdir / candidate).is_file():
                video_name = candidate
                break
    if video_name is None:
        raise FileNotFoundError(
            f"missing video: neither final.mp4 nor final.mp3 found in {workdir}"
        )

    for cover in ("cover_4x3.png", "cover_3x4.png"):
        if not (workdir / cover).is_file():
            raise FileNotFoundError(f"missing cover file: {cover}")

    materials = read_json(materials_path, {}) or {}
    douyin = materials.get("douyin")
    if not isinstance(douyin, dict):
        raise ValueError(f"invalid 06_materials.json: missing 'douyin' object in {materials_path}")

    title = str(douyin.get("title") or "").strip()
    body = str(douyin.get("body") or "").strip()
    tags = [str(t).strip() for t in (douyin.get("tags") or []) if str(t).strip()][:MAX_TAGS]

    manifest = {
        "schema_version": 1,
        "media_type": "video",
        "assets": {"video": video_name, "images": [], "cover": "cover_4x3.png"},
        "common": {"title": title, "body": body, "tags": list(tags)},
        "platforms": {
            "douyin": {
                "enabled": True,
                "action": "review",
                "title": title,
                "body": body,
                "tags": list(tags),
                "cover": "cover_4x3.png",
                "coverVertical": "cover_3x4.png",
            }
        },
    }

    out_path = workdir / "publish.json"
    write_json(out_path, manifest)
    return out_path
