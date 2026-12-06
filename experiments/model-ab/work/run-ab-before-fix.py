#!/usr/bin/env python3
from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import pkgutil
import re
import statistics
import sys
import time
from dataclasses import dataclass
from difflib import SequenceMatcher
from pathlib import Path
from typing import Any

os.environ.setdefault(
    "MODELSCOPE_CACHE",
    "/Volumes/LEGION_PSSD/toolchain/models/modelscope",
)
os.environ.setdefault("TQDM_DISABLE", "1")

pkgutil.walk_packages = lambda *args, **kwargs: iter(())

import numpy as np
import soundfile as sf
import torch
from funasr import AutoModel
import funasr.frontends.wav_frontend
import funasr.models.ct_transformer.model
import funasr.models.bicif_paraformer.cif_predictor
import funasr.models.fsmn_vad_streaming.encoder
import funasr.models.fsmn_vad_streaming.model
import funasr.models.monotonic_aligner.model
import funasr.models.normalize.global_mvn
import funasr.models.normalize.utterance_mvn
import funasr.models.paraformer.decoder
import funasr.models.paraformer.model
import funasr.models.sanm.encoder
import funasr.models.sense_voice.model
import funasr.models.specaug.specaug
import funasr.models.transformer.decoder
import funasr.models.transformer.encoder
import funasr.tokenizer.char_tokenizer
import funasr.tokenizer.hf_tokenizer
import funasr.tokenizer.sentencepiece_tokenizer
import funasr.tokenizer.whisper_tokenizer


ROOT = Path(__file__).resolve().parent
REFERENCE_TEXT = ROOT / "fixtures" / "reference.txt"
SAMPLE = ROOT / "fixtures" / "sample.wav"
WORK = ROOT / "work"
RESULTS_JSON = ROOT / "results.json"
RESULTS_MD = ROOT / "results.md"
REFERENCE_JSON = WORK / "reference.json"

OTHER_REVISION = "v2.0.4"
SENSEVOICE_ID = "iic/SenseVoiceSmall"
PARAFORMER_ID = "iic/speech_paraformer-large_asr_nat-zh-cn-16k-common-vocab8404-pytorch"
VAD_ID = "iic/speech_fsmn_vad_zh-cn-16k-common-pytorch"
PUNC_ID = "iic/punc_ct-transformer_zh-cn-common-vocab272727-pytorch"
ALIGNER_ID = "iic/speech_timestamp_prediction-v1-16k-offline"
FILLERS = ("就是说", "那个", "呃")

PUNCT_CATEGORY = {
    ",": "comma",
    "，": "comma",
    "、": "comma",
    ".": "period",
    "。": "period",
    "?": "question",
    "？": "question",
    "!": "exclamation",
    "！": "exclamation",
    ":": "colon",
    "：": "colon",
    ";": "semicolon",
    "；": "semicolon",
}


@dataclass
class TimedChar:
    char: str
    start_ms: float
    end_ms: float


def clean_text(text: str) -> str:
    text = re.sub(r"<\|[^|]+\|>", "", text)
    text = re.sub(r"[\U0001F000-\U0001FAFF\u2600-\u27BF]", "", text)
    return text.strip()


def is_content_char(char: str) -> bool:
    return bool(re.fullmatch(r"[\u3400-\u9fffA-Za-z0-9]", char))


def content_chars(text: str) -> list[str]:
    return [char for char in text if is_content_char(char)]


def punct_boundaries(text: str) -> dict[int, set[str]]:
    boundaries: dict[int, set[str]] = {}
    count = 0
    for char in text:
        if is_content_char(char):
            count += 1
        elif char in PUNCT_CATEGORY:
            boundaries.setdefault(count, set()).add(PUNCT_CATEGORY[char])
    return boundaries


def sensevoice_chars(result: dict[str, Any]) -> list[TimedChar]:
    words = result.get("words") or []
    stamps = result.get("timestamp") or []
    chars: list[TimedChar] = []
    for word, stamp in zip(words, stamps):
        pieces = list(str(word))
        width = (float(stamp[1]) - float(stamp[0])) / max(len(pieces), 1)
        for index, char in enumerate(pieces):
            if is_content_char(char):
                chars.append(
                    TimedChar(
                        char=char,
                        start_ms=float(stamp[0]) + width * index,
                        end_ms=float(stamp[0]) + width * (index + 1),
                    )
                )
    if not chars:
        raise RuntimeError(f"SenseVoice returned no timed characters: {result}")
    return chars


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def folder_bytes(*paths: Path) -> int:
    return sum(file.stat().st_size for path in paths for file in path.rglob("*") if file.is_file())


def alignment(
    reference: list[str], hypothesis: list[str]
) -> dict[int, int]:
    matcher = SequenceMatcher(None, reference, hypothesis, autojunk=False)
    pairs: dict[int, int] = {}
    for block in matcher.get_matching_blocks():
        for offset in range(block.size):
            pairs[block.a + offset] = block.b + offset
    return pairs


def map_reference_boundary(
    boundary: int,
    reference: list[str],
    hypothesis: list[str],
    pairs: dict[int, int],
) -> int | None:
    if boundary == 0:
        return 0
    if boundary == len(reference):
        return len(hypothesis)
    left = pairs.get(boundary - 1)
    right = pairs.get(boundary)
    if left is not None and right is not None and right == left + 1:
        return right
    if left is not None:
        return left + 1
    if right is not None:
        return right
    return None


def punctuation_metrics(reference_text: str, hypothesis_text: str) -> dict[str, Any]:
    reference_chars = content_chars(reference_text)
    hypothesis_chars = content_chars(hypothesis_text)
    pairs = alignment(reference_chars, hypothesis_chars)
    reference_boundaries = punct_boundaries(reference_text)
    hypothesis_boundaries = punct_boundaries(hypothesis_text)

    expected: dict[int, set[str]] = {}
    for boundary, categories in reference_boundaries.items():
        mapped = map_reference_boundary(boundary, reference_chars, hypothesis_chars, pairs)
        if mapped is not None:
            expected.setdefault(mapped, set()).update(categories)

    predicted = {boundary: set(categories) for boundary, categories in hypothesis_boundaries.items()}
    true_positive = 0
    for boundary in set(expected) & set(predicted):
        true_positive += len(expected[boundary] & predicted[boundary])
    predicted_count = sum(len(categories) for categories in predicted.values())
    expected_count = sum(len(categories) for categories in expected.values())
    precision = true_positive / predicted_count if predicted_count else 0.0
    recall = true_positive / expected_count if expected_count else 0.0
    f1 = 2 * precision * recall / (precision + recall) if precision + recall else 0.0
    return {
        "reference_punctuation": expected_count,
        "predicted_punctuation": predicted_count,
        "matched_punctuation": true_positive,
        "precision": precision,
        "recall": recall,
        "f1": f1,
        "expected": {str(key): sorted(value) for key, value in sorted(expected.items())},
        "predicted": {str(key): sorted(value) for key, value in sorted(predicted.items())},
    }


def filler_metrics(reference_text: str, hypothesis_text: str) -> dict[str, Any]:
    reference_chars = "".join(content_chars(reference_text))
    hypothesis_chars = "".join(content_chars(hypothesis_text))
    terms = {}
    retained = 0
    expected = 0
    extra = 0
    for term in FILLERS:
        reference_count = reference_chars.count(term)
        hypothesis_count = hypothesis_chars.count(term)
        matched = min(reference_count, hypothesis_count)
        retained += matched
        expected += reference_count
        extra += max(0, hypothesis_count - reference_count)
        terms[term] = {
            "reference": reference_count,
            "hypothesis": hypothesis_count,
            "retained": matched,
        }
    return {
        "retained": retained,
        "reference": expected,
        "rate": retained / expected if expected else 0.0,
        "extra": extra,
        "terms": terms,
    }


def timestamp_metrics(
    reference: list[TimedChar], hypothesis: list[TimedChar]
) -> dict[str, Any]:
    reference_chars = [item.char for item in reference]
    hypothesis_chars = [item.char for item in hypothesis]
    pairs = alignment(reference_chars, hypothesis_chars)
    start_errors: list[float] = []
    end_errors: list[float] = []
    combined: list[float] = []
    for reference_index, hypothesis_index in sorted(pairs.items()):
        start_error = abs(reference[reference_index].start_ms - hypothesis[hypothesis_index].start_ms)
        end_error = abs(reference[reference_index].end_ms - hypothesis[hypothesis_index].end_ms)
        start_errors.append(start_error)
        end_errors.append(end_error)
        combined.extend((start_error, end_error))
    if not combined:
        raise RuntimeError("no characters aligned for timestamp comparison")
    combined.sort()
    p95_index = min(len(combined) - 1, round(0.95 * (len(combined) - 1)))
    return {
        "matched_chars": len(pairs),
        "reference_chars": len(reference_chars),
        "hypothesis_chars": len(hypothesis_chars),
        "start_mae_ms": statistics.fmean(start_errors),
        "end_mae_ms": statistics.fmean(end_errors),
        "mae_ms": statistics.fmean(combined),
        "median_ms": statistics.median(combined),
        "p95_ms": combined[p95_index],
        "max_ms": combined[-1],
    }


def model_size_mib(paths: list[Path]) -> float:
    return folder_bytes(*paths) / (1024 * 1024)


def edit_distance(reference: list[str], hypothesis: list[str]) -> int:
    previous = list(range(len(hypothesis) + 1))
    for reference_index, reference_char in enumerate(reference, start=1):
        current = [reference_index]
        for hypothesis_index, hypothesis_char in enumerate(hypothesis, start=1):
            current.append(
                min(
                    current[-1] + 1,
                    previous[hypothesis_index] + 1,
                    previous[hypothesis_index - 1]
                    + (reference_char != hypothesis_char),
                )
            )
        previous = current
    return previous[-1]


def aligned_corpus_metrics(
    reference_chars: list[str],
    reference_text: str,
    hypothesis_text: str,
) -> dict[str, Any]:
    hypothesis_chars = content_chars(hypothesis_text)
    errors = edit_distance(reference_chars, hypothesis_chars)
    return {
        "errors": errors,
        "cer": errors / len(reference_chars) if reference_chars else 0.0,
        "reference_punctuation": punctuation_metrics(reference_text, hypothesis_text),
    }


def timed_median_ms(fn: Any, repeats: int) -> tuple[float, list[float]]:
    times: list[float] = []
    for _ in range(repeats):
        started = time.perf_counter()
        fn()
        times.append((time.perf_counter() - started) * 1000.0)
    return statistics.median(times), times


def run_sensevoice(
    model: Any,
    audio_path: Path,
) -> dict[str, Any]:
    result = model.generate(
        input=str(audio_path),
        language="zh",
        use_itn=False,
        output_timestamp=True,
        batch_size_s=60,
        disable_pbar=True,
    )[0]
    raw_text = clean_text(result["text"])
    return {
        "text": raw_text,
        "chars": sensevoice_chars(result),
        "result": result,
    }


def run_paraformer(
    asr: Any,
    vad: Any,
    punc: Any,
    audio: np.ndarray,
    sample_rate: int,
) -> dict[str, Any]:
    vad_result = vad.generate(
        input=audio,
        fs=sample_rate,
        max_single_segment_time=30000,
        disable_pbar=True,
    )[0]
    segments = vad_result.get("value") or []
    if not segments:
        segments = [[0, int(len(audio) / sample_rate * 1000)]]

    texts: list[str] = []
    chars: list[TimedChar] = []
    segment_rows = []
    for start_ms, end_ms in segments:
        start_sample = max(0, int(start_ms * sample_rate / 1000))
        end_sample = min(len(audio), int(end_ms * sample_rate / 1000))
        asr_result = asr.generate(
            input=audio[start_sample:end_sample],
            fs=sample_rate,
            output_timestamp=True,
            batch_size_s=60,
            disable_pbar=True,
        )[0]
        raw_text = clean_text(asr_result.get("text", ""))
        punc_result = punc.generate(input=raw_text, disable_pbar=True)[0]
        punctuated = clean_text(punc_result.get("text", raw_text))
        texts.append(punctuated)
        for stamp_index, stamp in enumerate(asr_result.get("timestamp") or []):
            chars_for_stamp = raw_text[stamp_index] if stamp_index < len(raw_text) else ""
            if not is_content_char(chars_for_stamp):
                continue
            chars.append(
                TimedChar(
                    char=chars_for_stamp,
                    start_ms=float(stamp[0]) + float(start_ms),
                    end_ms=float(stamp[1]) + float(start_ms),
                )
            )
        segment_rows.append(
            {
                "start_ms": start_ms,
                "end_ms": end_ms,
                "raw_text": raw_text,
                "punctuated_text": punctuated,
                "timestamp": asr_result.get("timestamp") or [],
            }
        )

    return {
        "text": "".join(texts),
        "chars": chars,
        "segments": segment_rows,
    }


def load_reference(
    aligner: Any,
    audio_path: Path,
    reference_text: str,
) -> list[TimedChar]:
    chars = content_chars(reference_text)
    sample_hash = file_sha256(audio_path)
    if REFERENCE_JSON.exists():
        cached = json.loads(REFERENCE_JSON.read_text())
        if (
            cached.get("sample_sha256") == sample_hash
            and cached.get("reference_text") == reference_text
        ):
            return [TimedChar(**item) for item in cached["chars"]]

    result = aligner.generate(
        input=(str(audio_path), " ".join(chars)),
        data_type=("sound", "text"),
        batch_size_s=300,
        disable_pbar=True,
    )[0]
    timestamps = result.get("timestamp") or []
    if len(timestamps) != len(chars):
        raise RuntimeError(
            f"fa-zh returned {len(timestamps)} timestamps for {len(chars)} reference characters"
        )
    timed = [
        TimedChar(char=char, start_ms=float(stamp[0]), end_ms=float(stamp[1]))
        for char, stamp in zip(chars, timestamps)
    ]
    REFERENCE_JSON.write_text(
        json.dumps(
            {
                "sample_sha256": sample_hash,
                "reference_text": reference_text,
                "model": ALIGNER_ID,
                "chars": [item.__dict__ for item in timed],
                "raw": result,
            },
            ensure_ascii=False,
            indent=2,
        )
        + "\n"
    )
    return timed


def markdown(results: dict[str, Any]) -> str:
    rows = results["pipelines"]
    lines = [
        "# 中文模型 A/B 实验结果",
        "",
        "同一段 20 秒中文口播，CPU 推理，固定线程数。字级时间戳以独立 Fa-zh 强制对齐结果为参考。",
        "",
        "| 方案 | 模型体积 MiB | 冷加载 s | 热推理中位数 s | RTF | 口语词保留 | 标点 F1 | 字级时间戳 MAE ms | P95 ms | 字级 CER |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for row in rows:
        lines.append(
            "| {name} | {size:.1f} | {load:.2f} | {latency:.2f} | {rtf:.3f} | "
            "{filler_text} | {punct_f1:.3f} | {timestamp_mae:.1f} | {timestamp_p95:.1f} | {cer:.3f} |".format(
                name=row["name"],
                size=row["model_mib"],
                load=row["load_seconds"],
                latency=row["latency_median_seconds"],
                rtf=row["rtf"],
                filler_text=row["filler_text"],
                punct_f1=row["punctuation"]["f1"],
                timestamp_mae=row["timestamps"]["mae_ms"],
                timestamp_p95=row["timestamps"]["p95_ms"],
                cer=row["corpus"]["cer"],
            )
        )
    lines += [
        "",
        "## 转写结果",
        "",
    ]
    for row in rows:
        lines += [
            f"### {row['name']}",
            "",
            row["text"],
            "",
        ]
    lines += [
        "## 口径",
        "",
        f"- 样本：`{results['sample']['path']}`，{results['sample']['duration_seconds']:.3f} 秒，SHA-256 `{results['sample']['sha256']}`。",
        f"- 参考文本：`{results['sample']['reference_text']}`。",
        f"- 模型版本：SenseVoice-small `master`，其余 `{OTHER_REVISION}`；CPU 线程：{results['environment']['threads']}；设备：{results['environment']['device']}。",
        "- RTF 为热推理中位耗时除以音频时长；冷加载不含下载时间。",
        "- 标点按逗号、句号、问号、感叹号、冒号、分号分类，在字符对齐后的边界上计算微平均 F1。",
        "- 口语词集合为 `就是说`、`那个`、`呃`；保留率按参考与预测的同词计数取较小值求和。",
        "- 字级时间戳只在参考与预测成功对齐的字符上计算，起止边界误差合并为 MAE；Fa-zh 是模型强制对齐参考，不是人工逐字标注。",
        "- 本次样本由 macOS Tingting TTS 合成，结论用于同条件模型取舍；真人口音与噪声泛化仍需在真实素材上复核。",
        "",
    ]
    return "\n".join(lines)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--threads", type=int, default=int(os.environ.get("CONCAT_MODEL_AB_THREADS", "4")))
    args = parser.parse_args()

    if not SAMPLE.exists():
        sys.exit(f"missing sample: {SAMPLE}; run fetch-models.sh first")
    WORK.mkdir(exist_ok=True)
    torch.set_num_threads(args.threads)
    torch.set_num_interop_threads(1)

    reference_text = REFERENCE_TEXT.read_text().strip()
    reference_chars = content_chars(reference_text)
    audio, sample_rate = sf.read(SAMPLE, dtype="float32")
    if audio.ndim != 1 or sample_rate != 16000:
        sys.exit(f"sample must be mono 16 kHz, got shape={audio.shape}, rate={sample_rate}")
    duration = len(audio) / sample_rate

    loaded: dict[str, Any] = {}
    load_seconds: dict[str, float] = {}
    started = time.perf_counter()
    loaded["sensevoice"] = AutoModel(
        model=SENSEVOICE_ID,
        device="cpu",
        disable_update=True,
    )
    load_seconds["sensevoice"] = time.perf_counter() - started

    started = time.perf_counter()
    loaded["paraformer"] = AutoModel(
        model=PARAFORMER_ID,
        model_revision=OTHER_REVISION,
        device="cpu",
        disable_update=True,
    )
    load_seconds["paraformer"] = time.perf_counter() - started

    started = time.perf_counter()
    loaded["vad"] = AutoModel(
        model=VAD_ID,
        model_revision=OTHER_REVISION,
        device="cpu",
        disable_update=True,
    )
    loaded["punc"] = AutoModel(
        model=PUNC_ID,
        model_revision=OTHER_REVISION,
        device="cpu",
        disable_update=True,
    )
    load_seconds["paraformer_pipeline"] = (
        load_seconds["paraformer"] + (time.perf_counter() - started)
    )

    started = time.perf_counter()
    loaded["aligner"] = AutoModel(
        model=ALIGNER_ID,
        model_revision=OTHER_REVISION,
        device="cpu",
        disable_update=True,
    )
    load_seconds["aligner"] = time.perf_counter() - started

    reference = load_reference(loaded["aligner"], SAMPLE, reference_text)

    sv_warm = run_sensevoice(loaded["sensevoice"], SAMPLE)
    pf_warm = run_paraformer(
        loaded["paraformer"], loaded["vad"], loaded["punc"], audio, sample_rate
    )
    sv_latency, sv_times = timed_median_ms(
        lambda: run_sensevoice(loaded["sensevoice"], SAMPLE), args.repeats
    )
    pf_latency, pf_times = timed_median_ms(
        lambda: run_paraformer(
            loaded["paraformer"], loaded["vad"], loaded["punc"], audio, sample_rate
        ),
        args.repeats,
    )

    rows = []
    for key, name, chars, text, latency, times, model_paths in [
        (
            "sensevoice",
            "SenseVoice-small",
            sv_warm["chars"],
            sv_warm["text"],
            sv_latency,
            sv_times,
            [Path(loaded["sensevoice"].model_path)],
        ),
        (
            "paraformer",
            "Paraformer + FSMN-VAD + CT-Punc",
            pf_warm["chars"],
            pf_warm["text"],
            pf_latency,
            pf_times,
            [
                Path(loaded["paraformer"].model_path),
                Path(loaded["vad"].model_path),
                Path(loaded["punc"].model_path),
            ],
        ),
    ]:
        filler = filler_metrics(reference_text, text)
        filler_text = f"{filler['retained']}/{filler['reference']} ({filler['rate']:.0%})"
        rows.append(
            {
                "id": key,
                "name": name,
                "model_paths": [str(path) for path in model_paths],
                "model_bytes": folder_bytes(*model_paths),
                "model_mib": model_size_mib(model_paths),
                "load_seconds": load_seconds[
                    "sensevoice" if key == "sensevoice" else "paraformer_pipeline"
                ],
                "latency_median_seconds": latency / 1000.0,
                "latency_runs_seconds": [value / 1000.0 for value in times],
                "rtf": latency / 1000.0 / duration,
                "text": text,
                "filler": filler,
                "filler_text": filler_text,
                "punctuation": punctuation_metrics(reference_text, text),
                "timestamps": timestamp_metrics(reference, chars),
                "corpus": aligned_corpus_metrics(reference_chars, reference_text, text),
                "timed_chars": [item.__dict__ for item in chars],
            }
        )

    results = {
        "schema": 1,
        "created_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "environment": {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "python": sys.version.split()[0],
            "torch": torch.__version__,
            "device": "cpu",
            "threads": args.threads,
            "funasr": __import__("funasr").__version__,
            "modelscope": __import__("modelscope").__version__,
        },
        "sample": {
            "path": str(SAMPLE.relative_to(ROOT)),
            "duration_seconds": duration,
            "sha256": file_sha256(SAMPLE),
            "reference_text": reference_text,
        },
        "pipelines": rows,
        "reference_alignment": {
            "model": ALIGNER_ID,
            "revision": OTHER_REVISION,
            "chars": [item.__dict__ for item in reference],
        },
        "repeats": args.repeats,
    }
    RESULTS_JSON.write_text(json.dumps(results, ensure_ascii=False, indent=2) + "\n")
    RESULTS_MD.write_text(markdown(results))
    print(RESULTS_MD.read_text())


if __name__ == "__main__":
    main()
