---
name: dub-video
description: Run the Concat videodub translation + voice-cloned dubbing workflow end to end, including options, subtitles, publishing bundles, and pronunciation fixes. Use when asked to dub or translate a video/audio, rerun a stage, cut silences, burn subtitles (overlay or bottom black bar), fix a mispronounced Chinese character, resume a dubbing workdir, inspect final outputs, or export publish.json for social publishing.
---

# Concat videodub workflow

The dubbing pipeline lives in `tools/videodub/` (Python + uv + IndexTTS-2.5), exposed through the Dubbing panel, the `concat-dub` bridge, the `concat-api` `dub.run`/`dub.cancel`/`dub.bundle` methods, and the `concat-mcp` `dub_start`/`dub_status`/`dub_wait`/`dub_cancel`/`dub_bundle` tools. It creates a Chinese dubbed cut, bilingual subtitles, covers, and a `publish.json` handoff without publishing to any platform.

## Paths and storage conventions

- Repo root: `D:\code\concat`; Cargo workspace root is `src/`, not the repo root.
- Unified video workspace on this machine: `D:\films\projects` for Concat projects, `D:\films\dubbing\<key>` for videodub workdirs, `D:\films\exports\<key>` for final deliverables.
- videodub code: `tools/videodub/dub.py`, `dubpipe/`.
- IndexTTS checkout and checkpoints are external (default `D:\code\IndexTTS`, checkpoints under `checkpoints/`).
- Never auto-post to Douyin/Bilibili/X. `dub.bundle` writes `publish.json`; the ego-browser publishing skill uploads and stops at review unless the user explicitly asks to click final publish.

## Environment on the Windows box

Set these before running `concat-cli.exe` or `dub.py` from a fresh shell:

```powershell
$env:PATH = "D:\concat-deps\onnxruntime-win-x64-1.28.0\lib;D:\concat-deps\ffmpeg\bin;$env:PATH"
$env:CONCAT_DUB_PROJECT = "D:\code\concat\tools\videodub"
$env:CONCAT_UV = "D:\miniconda3\Scripts\uv.exe"
$env:FFMPEG = "C:\Users\xinyu\.local\bin\ffmpeg.exe"
$env:FFPROBE = "C:\Users\xinyu\.local\bin\ffprobe.exe"
```

Missing ORT/ffmpeg DLLs make `concat-cli.exe` exit immediately with `-1073741515`. Prefer `uv run --directory tools/videodub python dub.py ...` or the API for automation; `pytest` runs with `uv run --directory tools/videodub pytest -q`.

## Preflight

```powershell
uv run --directory D:\code\concat\tools\videodub --no-sync python dub.py doctor --json
```

Checks `uv`, project `.venv`, IndexTTS (`config.yaml/gpt.pth/s2mel.pth`), whisper model cache, LLM gateway (`base_url/models`), `ffmpeg`, and `ffprobe`. Doctor always exits 0 and reports each item as data; diagnose missing pieces before a long run.

## Running and resuming

Panel: File → Dubbing (`Ctrl+Shift+D`), Options for cover theme, keep BGM, ignored cache, subtitle layout, Advanced for work root/resume directory/language/ASR/limits/trim silence.

API (one JSON-RPC request per line; response/events stream on stdout):

```powershell
$req = '{"jsonrpc":"2.0","id":1,"method":"dub.run","params":{"source":"D:\\films\\dubbing\\key\\source.mp4","workRoot":"D:\\films\\dubbing","resumeWorkdir":"D:\\films\\dubbing\\key","trimSilence":true,"burnSub":true,"subtitleLayout":"bar","noBgm":true,"noMaterials":true,"noSegmentFix":true}}'
& D:\code\concat\src\target\quick\concat-cli.exe api $req
```

- `resumeWorkdir` must be under `workRoot`; the API rejects `resume directory is outside work root`.
- Typical fast resume: `assemble` ~12s, cached `trim` ~0.3s, `burn` ~70–80s on the 189-segment episode.
- Only one dub job runs at a time; use `dub.cancel {job}` to stop one, keeping the workdir.
- `dub.run` validates `coverTheme`, `coverRatios`, `forceStage`, `silenceDb/Min/Margin`, and `subtitleLayout` (`overlay` or `bar`) before starting.
- Changes to `03_translate.json` text require deleting the matching `04_tts/seg_XXXX.wav`; existing clips are reused otherwise. Do not pass `forceStage: ["tts"]` unless every segment should be resynthesized.

## Subtitles and layouts

`subtitles` writes:

- `subs/zh.srt` and `subs/bilingual.srt`: deliverable SRTs, one cue per translated segment.
- `subs/zh.single.srt`: burn cue sheet, one line per cue; display width limit 64 half-width units (CJK=2, ASCII=1), overlong text split at punctuation/spaces into sequential timed cues with duration shared by display width.

`trim` remaps all three SRTs. `burn` options:

- `subtitleLayout: "overlay"` (default): burned on picture using the original overlay style; one-line cues only.
- `subtitleLayout: "bar"`: adds a black bar at the bottom (~14% of video height, even pixels; 1080p → 1920×1232 with 152px bar), writes `subs/zh.bar.ass`, centers single-line cues in the bar. `summary.json.final` stays `final_subbed.mp4`, and `summary.subtitle_layout` records the layout.

`trimSilence`: cuts internal silences from `05_dub.wav` (keeps leading/trailing and margins); defaults `silenceDb=-40`, `silenceMin=1.0`, `silenceMargin=0.15`.

## Pronunciation annotations (多音字)

IndexTTS-2.5 supports inline pronunciation control `<文字|读音>` in the text passed to TTS. Pinyin must be in `D:\code\IndexTTS\checkpoints\pinyin.vocab` (uppercase with tone number; `ü` written `v`):

- `率` read lǜ: `采样<率|LV4>`、`频<率|LV4>`; `率` read shuài would be `SHUAI4`.
- `行` xíng/háng: `<行|XING2>` / `<行|HANG2>`.
- English CMU and Japanese kana annotations also work (see IndexTTS README).

`03_translate.json` `zh` may contain annotations: `tts_worker.py` passes them to `IndexTTS2.infer()` unchanged, while `make_subtitles` strips `<...|...>` for display SRTs. To fix existing segments: back up `03_translate.json`, wrap the character(s), delete `04_tts/seg_XXXX.wav` for only those segment ids, then rerun `dub.run` with the same options; inspect new `subs/*.srt` (no `<`/`|`) and `summary.json`.

## Publishing handoff

```powershell
# Export bundle (requires 06_materials.json, covers, final media)
& D:\code\concat\src\target\quick\concat-cli.exe api '{"jsonrpc":"2.0","id":1,"method":"dub.bundle","params":{"workdir":"D:\\films\\dubbing\\sw_VAk0h5_k"}}'
```

`publish.json` uses relative filenames (`final_subbed.mp4`, `cover_4x3.png`, `cover_3x4.png`), `douyin.action = "review"`, and tags ≤5. Validate before browser upload:

```powershell
python C:\Users\xinyu\.pi\agent\skills\ego-browser\scripts\validate_bundle.py D:\films\dubbing\<key>\publish.json --json
python C:\Users\xinyu\.pi\agent\skills\ego-browser\scripts\ego_publish.py --bundle D:\films\dubbing\<key>\publish.json --platform douyin --dry-run
```

Then follow the ego-browser publishing skill: upload/fill/stop at review unless the user explicitly instructs clicking final publish in the current turn. Copy final deliverables to `D:\films\exports\<key>\`.

## Verification tips

- `ffprobe -v error -show_entries format=duration:stream=codec_name,width,height -of csv=p=0 <file>` checks duration/codec/resolution.
- Extract a frame with `ffmpeg -ss <t> -i final_subbed.mp4 -frames:v 1 -q:v 2 frame.jpg` to confirm subtitle layout/readability.
- `pytest` and Rust checks for `concat-dub`/`concat-api`/`concat-mcp` when changing pipeline or option plumbing.
- Build window/test binaries only in proportion to changes; `concat` links Slint + wgpu and takes several minutes.
