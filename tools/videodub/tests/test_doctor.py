from __future__ import annotations

import json
import pathlib
import urllib.error

import dub
from dubpipe import doctor


class _Response:
    status = 200

    def __enter__(self):
        return self

    def __exit__(self, *args):
        return False


def _all_ok(tmp_path, monkeypatch):
    venv = tmp_path / ".venv"
    venv.mkdir()
    indextts = tmp_path / "IndexTTS"
    ckpt = indextts / "checkpoints"
    ckpt.mkdir(parents=True)
    for name in ("config.yaml", "gpt.pth", "s2mel.pth"):
        (ckpt / name).write_bytes(b"x")
    whisper = tmp_path / "whisper"
    whisper.mkdir()
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    for name in ("uv", "ffmpeg", "ffprobe"):
        (bin_dir / name).write_bytes(b"x")
    monkeypatch.setattr(doctor.config, "ROOT", tmp_path)
    monkeypatch.setattr(doctor.config, "INDEXTTS_DIR", indextts)
    monkeypatch.setattr(doctor.config, "INDEXTTS_CKPT", ckpt)
    monkeypatch.setattr(doctor.config, "WHISPER_DIR", whisper)
    monkeypatch.setattr(doctor.config, "WHISPER_MODEL", "tiny")
    monkeypatch.setattr(doctor.config, "UV", str(bin_dir / "uv"))
    monkeypatch.setattr(doctor.config, "FFMPEG", str(bin_dir / "ffmpeg"))
    monkeypatch.setattr(doctor.config, "FFPROBE", str(bin_dir / "ffprobe"))
    monkeypatch.setattr(
        doctor.config,
        "llm_config",
        lambda: {
            "base_url": "http://127.0.0.1:3425/v1",
            "api_key": "sk-test",
            "model": "test-model",
        },
    )
    monkeypatch.setattr(doctor.urllib.request, "urlopen", lambda req, timeout: _Response())


def test_doctor_reports_every_check_when_configured(tmp_path, monkeypatch):
    _all_ok(tmp_path, monkeypatch)
    data = doctor.report()
    assert data["ok"] is True
    names = [check["name"] for check in data["checks"]]
    assert names == ["uv", "venv", "indextts", "whisper", "llm", "ffmpeg", "ffprobe"]
    assert all(check["ok"] for check in data["checks"])
    text = doctor.format_text(data)
    assert "[ok] indextts:" in text
    assert "overall: ok" in text


def test_doctor_names_missing_indextts_and_unreachable_gateway(tmp_path, monkeypatch):
    _all_ok(tmp_path, monkeypatch)
    missing = tmp_path / "not-there"
    monkeypatch.setattr(doctor.config, "INDEXTTS_DIR", missing)
    monkeypatch.setattr(doctor.urllib.request, "urlopen", lambda req, timeout: (_ for _ in ()).throw(urllib.error.URLError("refused")))
    data = doctor.report()
    assert data["ok"] is False
    by_name = {check["name"]: check for check in data["checks"]}
    assert by_name["indextts"]["ok"] is False
    assert str(missing) in by_name["indextts"]["detail"]
    assert "INDEXTTS_DIR" in by_name["indextts"]["detail"]
    assert by_name["llm"]["ok"] is False
    assert "unreachable" in by_name["llm"]["detail"]
    assert "[missing] llm:" in doctor.format_text(data)


def test_doctor_json_cli_exits_zero(monkeypatch, capsys):
    monkeypatch.setattr(
        doctor,
        "report",
        lambda: {"ok": False, "checks": [{"name": "uv", "ok": False, "detail": "missing"}]},
    )
    assert dub.main(["doctor", "--json"]) == 0
    printed = json.loads(capsys.readouterr().out)
    assert printed["checks"][0]["name"] == "uv"
    assert printed["ok"] is False
    assert dub.main(["doctor"]) == 0
    assert "[missing] uv: missing" in capsys.readouterr().out
