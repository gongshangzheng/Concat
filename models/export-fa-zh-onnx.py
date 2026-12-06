#!/usr/bin/env python3
"""Export Fa-zh (`iic/speech_timestamp_prediction-v1-16k-offline`) to ONNX.

The mirror carries Fa-zh as the PyTorch checkpoint ModelScope publishes, and
the engine's runtime (`ort`) loads ONNX graphs, so the checkpoint is exported
here and the graph is what `models/manifest.toml` lists.

The graph FunASR's own export path would produce: it swaps the CIF predictor
for the traceable one (`CifPredictorV3Export`, whose `cif_wo_hidden_export`
unrolls the integration loop over tensor ops) and leaves the rest of the
aligner - the SAN-M encoder - as it is.  The front end stays outside the
graph, the way `parakeet.rs` and the sherpa-onnx exports keep it: the model
takes LFR-and-CMVN features (`config.yaml`'s `lfr_m: 7`, `lfr_n: 6`,
`n_mels: 80`, so 560 columns) and `am.mvn` supplies the statistics, both of
which the mirror already carries.

    export-fa-zh-onnx.py --model-dir <snapshot> --out <file.onnx>

`--model-dir` is the ModelScope snapshot that holds `model.pt`, `config.yaml`
and `tokens.json`; nothing is downloaded.  Output shape:

    speech        [N, T, 560]  float32   LFR + CMVN features
    speech_lengths[N]          int32     frames per item
    token_num     [N]          int32     characters to align + 1
    -> us_alphas  [N, 3T]      float32   upsampled CIF weights
       us_peaks   [N, 3T]      float32   CIF fire positions

`funasr.utils.timestamp_tools.ts_prediction_lfr6_standard` turns those two
into the per-character times; it stays in the caller, as it does in FunASR.

The script checks itself: after export it runs the graph through onnxruntime
on the same features it traced with and refuses to write a file whose fire
positions differ from PyTorch's.  `models/verify-chinese-onnx.py` is the
end-to-end check against real audio.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import pkgutil
import sys
from pathlib import Path

os.environ.setdefault("TQDM_DISABLE", "1")

# FunASR walks its entry points on import and reaches for a network index;
# the experiment harness in `experiments/model-ab` does the same thing.
pkgutil.walk_packages = lambda *args, **kwargs: iter(())

import numpy as np
import onnx
import onnxruntime as ort
import torch
from funasr import AutoModel
import funasr.frontends.wav_frontend
import funasr.models.bicif_paraformer.cif_predictor
import funasr.models.monotonic_aligner.model
import funasr.models.normalize.global_mvn
import funasr.models.normalize.utterance_mvn
import funasr.models.sanm.encoder
import funasr.models.specaug.specaug
import funasr.models.transformer.encoder
import funasr.tokenizer.char_tokenizer
from funasr.models.bicif_paraformer.cif_predictor import CifPredictorV3Export

def traceable_pad_mask(lengths: torch.Tensor) -> torch.Tensor:
    """`make_pad_mask`, in a form that traces.

    FunASR's own `make_pad_mask` calls `lengths.tolist()` and sizes the mask
    from the Python integer it gets back, which bakes the traced length into
    the graph: an export would then only accept the length it was traced at.
    Building the range from `lengths.max()` keeps a length tensor in the
    graph, so ONNX emits a `Range` node and any length works.

    The mask covers `lengths.max()` frames, so one run takes one utterance
    whose length is its own frame count - a padded batch would have to mask
    up to the padded length, and `mask * frames` would refuse it loudly
    rather than mis-align.
    """
    frames = torch.arange(0, lengths.max(), dtype=lengths.dtype, device=lengths.device)
    return frames[None, :] >= lengths[:, None]

INPUT_NAMES = ["speech", "speech_lengths", "token_num"]
OUTPUT_NAMES = ["us_alphas", "us_peaks"]


class FaZhGraph(torch.nn.Module):
    """The aligner as a graph: encoder, then the traceable CIF predictor."""

    def __init__(self, aligner: torch.nn.Module, predictor: torch.nn.Module):
        super().__init__()
        self.aligner = aligner
        self.predictor = predictor

    def forward(
        self,
        speech: torch.Tensor,
        speech_lengths: torch.Tensor,
        token_num: torch.Tensor,
    ):
        encoder_out, encoder_out_lens = self.aligner.encode(speech, speech_lengths)
        valid = (~traceable_pad_mask(encoder_out_lens)).to(encoder_out.dtype)
        mask = valid[:, None, :]
        us_alphas, us_peaks = self.predictor.get_upsample_timestmap(
            encoder_out, mask, token_num
        )
        return us_alphas, us_peaks


def digest(path: Path) -> str:
    sha = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            sha.update(block)
    return sha.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--model-dir", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--opset", type=int, default=17)
    parser.add_argument(
        "--frames",
        type=int,
        default=400,
        help="frames of dummy features to trace with (any length works: T is dynamic)",
    )
    parser.add_argument("--threads", type=int, default=4)
    args = parser.parse_args()

    torch.set_num_threads(args.threads)
    torch.manual_seed(20240717)

    # The SAN-M encoder builds its own padding mask while it encodes, and
    # that one has to trace too.  Same function, same shape, dynamic range.
    import funasr.models.sanm.encoder as sanm_encoder

    sanm_encoder.make_pad_mask = lambda lengths, *a, **k: traceable_pad_mask(lengths)

    aligner = AutoModel(
        model=str(args.model_dir),
        device="cpu",
        disable_update=True,
        disable_pbar=True,
        disable_log=True,
    )
    model = aligner.model.eval()
    if model.__class__.__name__ != "MonotonicAligner":
        raise SystemExit(f"{args.model_dir} holds {model.__class__.__name__}, not MonotonicAligner")

    predictor = CifPredictorV3Export(model.predictor).eval()
    graph = FaZhGraph(model, predictor).eval()

    # Dummy features: shaped like the front end's output, and a token count
    # that the scaling in the predictor divides by (a real one is chars + 1).
    frames = args.frames
    speech = torch.randn(1, frames, 560, dtype=torch.float32)
    speech_lengths = torch.tensor([frames], dtype=torch.int32)
    token_num = torch.tensor([24], dtype=torch.int32)

    with torch.no_grad():
        expected_alphas, expected_peaks = graph(speech, speech_lengths, token_num)
    del expected_alphas, expected_peaks

    args.out.parent.mkdir(parents=True, exist_ok=True)
    tmp = args.out.with_suffix(".tmp.onnx")
    torch.onnx.export(
        graph,
        (speech, speech_lengths, token_num),
        str(tmp),
        opset_version=args.opset,
        input_names=INPUT_NAMES,
        output_names=OUTPUT_NAMES,
        dynamic_axes={
            "speech": {0: "N", 1: "T"},
            "speech_lengths": {0: "N"},
            "token_num": {0: "N"},
            "us_alphas": {0: "N", 1: "3T"},
            "us_peaks": {0: "N", 1: "3T"},
        },
        do_constant_folding=True,
        # A fixed trace: the CIF integration loop unrolls into graph ops.
        dynamo=False,
    )

    onnx_model = onnx.load(str(tmp))
    onnx.checker.check_model(onnx_model)
    meta = {
        "model_type": "fa_zh_timestamp_prediction",
        "comment": "iic/speech_timestamp_prediction-v1-16k-offline",
        "lfr_window_size": "7",
        "lfr_window_shift": "6",
        "n_mels": "80",
        "input_dim": "560",
        "upsample_times": str(predictor.upsample_times),
        "threshold": str(predictor.threshold),
        "blank_id": "",
        "version": "1",
    }
    for key, value in meta.items():
        entry = onnx_model.metadata_props.add()
        entry.key = key
        entry.value = value
    onnx.save(onnx_model, str(tmp))

    session = ort.InferenceSession(str(tmp), providers=["CPUExecutionProvider"])

    # Two lengths: the one it was traced at, and another, because a mask
    # frozen at the traced length is exactly the bug this check is for.
    checks = []
    for frames_now in (frames, frames - 53):
        if frames_now <= 0:
            continue
        speech_now = torch.randn(1, frames_now, 560, dtype=torch.float32)
        lens_now = torch.tensor([frames_now], dtype=torch.int32)
        with torch.no_grad():
            torch_alphas, torch_peaks = graph(speech_now, lens_now, token_num)
        onnx_alphas, onnx_peaks = session.run(
            OUTPUT_NAMES,
            {
                "speech": speech_now.numpy(),
                "speech_lengths": lens_now.numpy(),
                "token_num": token_num.numpy(),
            },
        )
        fires_torch = np.flatnonzero(torch_peaks.numpy()[0] >= 1.0 - 1e-4)
        fires_onnx = np.flatnonzero(onnx_peaks[0] >= 1.0 - 1e-4)
        checks.append(
            {
                "frames": frames_now,
                "output_frames": int(onnx_peaks.shape[1]),
                "max_abs_alphas": float(
                    np.max(np.abs(onnx_alphas - torch_alphas.numpy()))
                ),
                "max_abs_peaks": float(np.max(np.abs(onnx_peaks - torch_peaks.numpy()))),
                "fire_positions_torch": fires_torch.tolist(),
                "fire_positions_onnx": fires_onnx.tolist(),
                "same_fire_positions": bool(np.array_equal(fires_torch, fires_onnx)),
            }
        )

    summary = {
        "out": str(args.out),
        "opset": args.opset,
        "inputs": [
            {"name": i.name, "shape": list(i.shape), "type": i.type}
            for i in session.get_inputs()
        ],
        "outputs": [
            {"name": o.name, "shape": list(o.shape), "type": o.type}
            for o in session.get_outputs()
        ],
        "checks": checks,
        "nodes": len(onnx_model.graph.node),
    }
    print(json.dumps(summary, indent=2))
    if not all(check["same_fire_positions"] for check in checks):
        tmp.unlink(missing_ok=True)
        raise SystemExit("ONNX disagrees with PyTorch; nothing written")
    if not all(check["max_abs_alphas"] <= 1e-4 for check in checks):
        tmp.unlink(missing_ok=True)
        raise SystemExit("ONNX alphas drift from PyTorch; nothing written")

    tmp.replace(args.out)
    print(
        json.dumps(
            {
                "file": str(args.out),
                "bytes": args.out.stat().st_size,
                "sha256": digest(args.out),
            },
            indent=2,
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
