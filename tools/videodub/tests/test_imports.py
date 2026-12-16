from __future__ import annotations

import pathlib
import subprocess
import sys

import dubpipe.config
import dubpipe.pipeline
import dubpipe.subtitle
import dubpipe.utils

TOOL_DIR = pathlib.Path(__file__).resolve().parent.parent


def test_dub_help_lists_run():
    proc = subprocess.run(
        [sys.executable, "dub.py", "--help"],
        cwd=TOOL_DIR,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    assert proc.returncode == 0, proc.stderr
    assert "run" in proc.stdout


def test_core_modules_importable():
    assert dubpipe.config.ROOT.name == "videodub"
    assert dubpipe.utils.srt_time(1.5) == "00:00:01,500"
    assert callable(dubpipe.subtitle.make_subtitles)
    assert callable(dubpipe.pipeline.run)
