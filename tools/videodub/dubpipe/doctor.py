"""Environment diagnostics for videodub; run with `dub.py doctor [--json]`."""
from __future__ import annotations

import pathlib
import shutil
import urllib.error
import urllib.request

from . import config

# Checks whose failure makes the overall report not ok. `venv` is only a
# hint: uv syncs a missing environment on the first real run.
REQUIRED = ("uv", "indextts", "whisper", "llm", "ffmpeg", "ffprobe")


def _find(program: str) -> str | None:
    path = pathlib.Path(program)
    if path.is_file():
        return str(path)
    return shutil.which(program)


def _llm_check(add) -> None:
    try:
        cfg = config.llm_config()
        base_url = str(cfg.get("base_url") or "").rstrip("/")
        key = str(cfg.get("api_key") or "")
        model = str(cfg.get("model") or "")
        if not base_url:
            add("llm", False, "base_url is empty (set VDUB_LLM_BASE_URL)")
            return
        headers = {"Authorization": f"Bearer {key}"} if key else {}
        request = urllib.request.Request(base_url + "/models", headers=headers)
        try:
            with urllib.request.urlopen(request, timeout=2) as response:
                status = getattr(response, "status", 200)
            add("llm", 200 <= status < 500, f"{base_url} · model {model} · HTTP {status}")
        except urllib.error.HTTPError as error:
            # An HTTP answer means the gateway is up even when this path is
            # refused or missing; a 5xx says it is unhealthy.
            add("llm", error.code < 500, f"{base_url} · model {model} · HTTP {error.code}")
        except Exception as error:  # noqa: BLE001
            add(
                "llm",
                False,
                f"{base_url} unreachable: {error} (set VDUB_LLM_BASE_URL/VDUB_LLM_API_KEY)",
            )
    except Exception as error:  # noqa: BLE001
        add("llm", False, f"config error: {error}")


def report() -> dict:
    """Return `{"ok": bool, "checks": [{"name", "ok", "detail"}]}`.

    Every check converts its own failure into data, so running doctor never
    raises; the CLI still exits 0 and the report says what is missing.
    """
    checks: list[dict] = []

    def add(name: str, ok: bool, detail: object) -> None:
        checks.append({"name": name, "ok": bool(ok), "detail": str(detail)})

    found_uv = _find(config.UV)
    add("uv", bool(found_uv), found_uv or f"not found: {config.UV} (set UV or PATH)")

    venv = pathlib.Path(config.ROOT) / ".venv"
    add(
        "venv",
        venv.is_dir(),
        str(venv) if venv.is_dir() else f"missing {venv}; the first run will sync it",
    )

    base = pathlib.Path(config.INDEXTTS_DIR)
    ckpt = pathlib.Path(config.INDEXTTS_CKPT)
    if not base.is_dir():
        add("indextts", False, f"missing directory {base} (set INDEXTTS_DIR)")
    elif not ckpt.is_dir():
        add("indextts", False, f"missing checkpoints directory {ckpt} (set INDEXTTS_CKPT)")
    else:
        wanted = [ckpt / "config.yaml", ckpt / "gpt.pth", ckpt / "s2mel.pth"]
        missing = [str(path) for path in wanted if not path.is_file()]
        add(
            "indextts",
            not missing,
            str(base) if not missing else "missing " + ", ".join(missing),
        )

    whisper = pathlib.Path(config.WHISPER_DIR)
    add(
        "whisper",
        whisper.is_dir(),
        f"{whisper} (model {config.WHISPER_MODEL})"
        if whisper.is_dir()
        else f"missing directory {whisper} (set VDUB_WHISPER_DIR)",
    )

    _llm_check(add)

    for name, setting, program in (
        ("ffmpeg", "FFMPEG", config.FFMPEG),
        ("ffprobe", "FFPROBE", config.FFPROBE),
    ):
        found = _find(program)
        add(name, bool(found), found or f"not found: {program} (set {setting} or PATH)")

    ok = all(check["ok"] for check in checks if check["name"] in REQUIRED)
    return {"ok": ok, "checks": checks}


def format_text(data: dict) -> str:
    """The human-readable form: one `[ok]/[missing] name: detail` row each."""
    lines = [
        f"[{'ok' if check['ok'] else 'missing'}] {check['name']}: {check['detail']}"
        for check in data["checks"]
    ]
    lines.append("overall: " + ("ok" if data["ok"] else "missing some dependencies"))
    return "\n".join(lines)
