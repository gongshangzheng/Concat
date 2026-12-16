"""Paths, defaults and LLM credentials."""
from __future__ import annotations

import json
import os
import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
WORK = pathlib.Path(os.environ.get("VDUB_WORK", ROOT / "work"))

# IndexTTS checkout (installed with `uv sync --extra webui`)
INDEXTTS_DIR = pathlib.Path(os.environ.get("INDEXTTS_DIR", r"D:\code\IndexTTS"))
INDEXTTS_CKPT = pathlib.Path(os.environ.get("INDEXTTS_CKPT", INDEXTTS_DIR / "checkpoints"))

# faster-whisper model cache
WHISPER_DIR = pathlib.Path(os.environ.get("VDUB_WHISPER_DIR", r"D:\models\whisper"))
WHISPER_MODEL = os.environ.get("VDUB_ASR_MODEL", "large-v3-turbo")

FFMPEG = os.environ.get("FFMPEG", "ffmpeg")
FFPROBE = os.environ.get("FFPROBE", "ffprobe")
UV = os.environ.get("UV", "uv")

# Defaults for dubbing
DEFAULT_LANG = "ZH"        # IndexTTS-2.5 target language code
DEFAULT_EMO_ALPHA = 1.0    # how strongly the per-segment emotion prompt applies
DEFAULT_SUBTITLE_LAYOUT = "overlay"
SUBTITLE_LAYOUTS = ("overlay", "bar")
MAX_REF_SECONDS = 12.0     # IndexTTS cuts speaker prompt at 15s; stay under
MAX_SEG_SECONDS = 11.0     # ASR segments longer than this get split before TTS
MAX_SEG_CHARS = 110

# Cover rendering defaults (kept in sync with covers.py)
from .covers import COVER_THEMES as COVER_THEME_CHOICES  # noqa: E402

DEFAULT_COVER_THEME = "tech-grid"
DEFAULT_COVER_RATIOS = ("4:3", "3:4")


def _pi_llm() -> dict:
    """Read the local OpenAI-compatible gateway used by the pi agent."""
    home = pathlib.Path(os.environ.get("USERPROFILE", pathlib.Path.home()))
    models = home / ".pi" / "agent" / "models.json"
    settings = home / ".pi" / "agent" / "settings.json"
    out = {}
    try:
        cfg = json.loads(models.read_text(encoding="utf-8"))
        provider = next(iter(cfg.get("providers", {}).values()))
        out["base_url"] = provider.get("baseUrl", "")
        out["api_key"] = provider.get("apiKey", "")
        try:
            st = json.loads(settings.read_text(encoding="utf-8"))
            out["model"] = st.get("defaultModel", "")
        except Exception:
            out["model"] = ""
    except Exception:
        pass
    return out


def llm_config() -> dict:
    pi = _pi_llm()
    base_url = os.environ.get("VDUB_LLM_BASE_URL") or pi.get("base_url") or "http://127.0.0.1:3425/v1"
    if not base_url.rstrip("/").endswith("/v1"):
        base_url = base_url.rstrip("/") + "/v1"
    return {
        "base_url": base_url,
        "api_key": os.environ.get("VDUB_LLM_API_KEY") or pi.get("api_key") or "sk-local",
        "model": os.environ.get("VDUB_LLM_MODEL") or pi.get("model") or "opencode-go/deepseek-v4.1-flash",
    }
