from __future__ import annotations

import json
import pathlib

import pytest

import dub
from dubpipe.bundle import export_bundle

MATERIALS = {
    "title": "中文标题",
    "titles": ["中文标题"],
    "description": "简介\n原视频：https://example.com/watch?v=abc",
    "tags": ["中文配音", "译制", "知识分享", "视频搬运", "科技", "额外标签"],
    "source_link": "https://example.com/watch?v=abc",
    "cover_sources": [],
    "copy_sources": [],
    "bilibili": {"title": "B站标题", "description": "简介\n原视频：https://example.com/watch?v=abc",
                 "tags": ["中文配音", "译制"]},
    "douyin": {
        "title": "抖音短视频标题",
        "body": "首句抓人。\n原视频：https://example.com/watch?v=abc",
        "tags": ["tag1", "tag2", "tag3", "tag4", "tag5", "tag6"],
    },
}


def _make_workdir(tmp_path: pathlib.Path, *, video: str | None = "final.mp4",
                  covers=("cover_4x3.png", "cover_3x4.png"), materials: bool = True) -> pathlib.Path:
    wd = tmp_path / "work"
    wd.mkdir(parents=True, exist_ok=True)
    if video is not None:
        (wd / video).write_bytes(b"fake media")
    for c in covers:
        (wd / c).write_bytes(b"fake png")
    if materials:
        (wd / "06_materials.json").write_text(json.dumps(MATERIALS, ensure_ascii=False), encoding="utf-8")
    return wd


def _read(path: pathlib.Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def test_export_bundle_writes_expected_publish_json(tmp_path):
    wd = _make_workdir(tmp_path)
    out = export_bundle(wd)
    assert out == wd / "publish.json"
    assert out.is_file()

    data = _read(out)
    assert data["schema_version"] == 1
    assert data["media_type"] == "video"
    assert data["assets"] == {"video": "final.mp4", "images": [], "cover": "cover_4x3.png"}
    assert data["assets"]["video"] == "final.mp4"
    assert data["assets"]["cover"] == "cover_4x3.png"

    dy = data["platforms"]["douyin"]
    assert dy["enabled"] is True
    assert dy["action"] == "review"
    assert dy["cover"] == "cover_4x3.png"
    assert dy["coverVertical"] == "cover_3x4.png"
    assert dy["title"] == MATERIALS["douyin"]["title"]
    assert dy["body"] == MATERIALS["douyin"]["body"]
    assert len(dy["tags"]) <= 5
    assert dy["tags"] == MATERIALS["douyin"]["tags"][:5]

    common = data["common"]
    assert common["title"] == MATERIALS["douyin"]["title"]
    assert common["body"] == MATERIALS["douyin"]["body"]
    assert len(common["tags"]) <= 5
    assert common["tags"] == MATERIALS["douyin"]["tags"][:5]

    # Only relative file names, no absolute paths.
    raw = out.read_text(encoding="utf-8")
    assert str(wd) not in raw
    assert str(tmp_path) not in raw


def test_export_bundle_accepts_audio_only_final_mp3(tmp_path):
    wd = _make_workdir(tmp_path, video="final.mp3")
    data = _read(export_bundle(wd))
    assert data["assets"]["video"] == "final.mp3"
    assert data["media_type"] == "video"


def test_export_bundle_missing_final_media(tmp_path):
    wd = _make_workdir(tmp_path, video=None)
    with pytest.raises(FileNotFoundError) as exc:
        export_bundle(wd)
    msg = str(exc.value)
    assert "final.mp4" in msg
    assert "missing video" in msg
    assert not (wd / "publish.json").exists()


def test_export_bundle_prefers_mp4_over_mp3(tmp_path):
    wd = _make_workdir(tmp_path, video="final.mp4")
    (wd / "final.mp3").write_bytes(b"fake audio")
    assert _read(export_bundle(wd))["assets"]["video"] == "final.mp4"


def test_export_bundle_prefers_summary_final(tmp_path):
    wd = _make_workdir(tmp_path, video="final.mp4")
    (wd / "final_subbed.mp4").write_bytes(b"burnt")
    (wd / "summary.json").write_text(
        json.dumps({"final": str(wd / "final_subbed.mp4")}), encoding="utf-8"
    )
    assert _read(export_bundle(wd))["assets"]["video"] == "final_subbed.mp4"
    # A summary pointing outside the workdir is ignored; the fallback wins.
    (wd / "summary.json").write_text(json.dumps({"final": "C:/elsewhere/x.mp4"}), encoding="utf-8")
    assert _read(export_bundle(wd))["assets"]["video"] == "final.mp4"


def test_export_bundle_missing_vertical_cover(tmp_path):
    wd = _make_workdir(tmp_path, covers=("cover_4x3.png",))
    with pytest.raises(FileNotFoundError) as exc:
        export_bundle(wd)
    assert "cover_3x4.png" in str(exc.value)
    assert not (wd / "publish.json").exists()


def test_export_bundle_missing_horizontal_cover(tmp_path):
    wd = _make_workdir(tmp_path, covers=("cover_3x4.png",))
    with pytest.raises(FileNotFoundError) as exc:
        export_bundle(wd)
    assert "cover_4x3.png" in str(exc.value)
    assert not (wd / "publish.json").exists()


def test_export_bundle_missing_materials(tmp_path):
    wd = _make_workdir(tmp_path, materials=False)
    with pytest.raises(FileNotFoundError) as exc:
        export_bundle(wd)
    assert "06_materials.json" in str(exc.value)
    assert not (wd / "publish.json").exists()


def test_cli_export_bundle_success(tmp_path, capsys):
    wd = _make_workdir(tmp_path)
    rc = dub.main(["export-bundle", str(wd)])
    assert rc == 0
    out = capsys.readouterr().out
    assert "publish.json" in out
    assert (wd / "publish.json").is_file()


def test_cli_export_bundle_missing_files_returns_1(tmp_path, capsys):
    wd = _make_workdir(tmp_path, video=None)
    rc = dub.main(["export-bundle", str(wd)])
    assert rc == 1
    err = capsys.readouterr().err
    assert "ERROR:" in err
    assert "final.mp4" in err
    assert not (wd / "publish.json").exists()

    wd2 = _make_workdir(tmp_path / "second", covers=("cover_4x3.png",))
    rc2 = dub.main(["export-bundle", str(wd2)])
    assert rc2 == 1
    err2 = capsys.readouterr().err
    assert "cover_3x4.png" in err2

    wd3 = _make_workdir(tmp_path / "third", materials=False)
    rc3 = dub.main(["export-bundle", str(wd3)])
    assert rc3 == 1
    assert "06_materials.json" in capsys.readouterr().err
