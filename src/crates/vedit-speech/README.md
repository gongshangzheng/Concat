# vedit-speech

Chinese speech transcription for the vedit workflow: the model bundle, the
decoder's own output, and the character-timed transcript the review tools cut
on.

## What it does

The chain the design picked (D4, `experiments/model-ab`) is two models.
SenseVoiceSmall hears the speech and puts the punctuation in; Fa-zh aligns
that text to the sound so every character has a start and an end.

- `bundle` — the twelve files the two models are installed as, and the error
  that names the model that is not there. A test checks the table against
  `models/manifest.toml` and against `concat-host`'s `CHINESE_SPEECH_MODELS`,
  so the three cannot drift apart.
- `sensevoice` — the decoder's output: its event tags read into language,
  emotion, event and normalisation; the spoken text left exactly as the model
  wrote it, colloquial words and punctuation included; the coarse per-token
  times.
- `transcript` — that text fused with the aligner's per-character times, split
  into sentences, with the measurement of how far the times are from a
  reference.

Times are milliseconds from the start of the clip, as both models report
them. Concat's document time is applied at the command that builds the edit,
not here, so nothing rounds twice. The models are Apache-2.0 and none is
shipped.

## Commands

```sh
cargo test -p vedit-speech
cargo clippy -p vedit-speech --all-targets
cargo fmt -p vedit-speech -- --check
```

## What is not delivered, and why

**This crate does not run either model.** Both are mirrored as PyTorch
checkpoints (`model.pt`, `models-v1`: 936 291 369 B and 158 469 618 B), and
`ort` — the runtime the rest of Concat's models go through — loads ONNX
graphs, which the mirror does not carry. Task 3.2 mirrored exactly what
ModelScope serves; nothing on this machine can turn those checkpoints into
graphs that ship, and the release that carries them cannot be filled from
here (the network is blocked, and 1.1 GB of new assets would need the mirror
workflow and a `models/manifest.toml` row each, which is outside this task's
write scope).

So the inference half of task 3.3 is missing, and with it the sentence-level
claim in the acceptance criteria — "样例素材转写含口语词与标点" — can only be
shown against recorded model output, not against a run of our own. What is
here is the half that can be verified today: every piece that sits between the
models' answers and the timestamps a cut is made on.

Closing the gap takes one of two routes:

1. **Export ONNX graphs and mirror them.** SenseVoice's SAN-M encoder plus CTC
   head, and Fa-zh's aligner, are exportable; the engine then runs them
   through `concat-infer` the way `parakeet.rs` runs its three graphs, and
   `concat-speech` gains a Chinese recogniser. Cost: about 1.1 GB more on the
   mirror, a conversion step that has to be reproducible, and the digest rows
   this crate's table already expects (they change from `model.pt` to
   `model.onnx`).
2. **Read the checkpoints in Rust.** The `.pt` files are zip archives of
   tensors, so a state-dict reader plus a SAN-M implementation in plain Rust
   would run them without ONNX. It is a week of work and a large amount of
   numerics to validate against the Python reference, which the venv at
   `/Volumes/LEGION_PSSD/toolchain/venvs/concat-model-ab` can do (funasr runs
   offline on the cached snapshots).

Route 1 is what D4 assumes; route 2 is the only one that works with the assets
the mirror already has.

## Measurements

`experiments/model-ab/fixtures/sample.wav` is 20.000 s of Chinese read aloud,
with `呃` twice, `那个` once, and commas, a question mark and a full stop. Both
numbers below are measured by the tests in this crate, on the recorded output
of both models for that clip.

The decoder keeps the words that were said: `呃` twice, `那个` once, every
punctuation mark, and all 54 spoken characters, with 63 tokens in all.

The decoder's own times are not good enough to cut on:

| Transcription | Start MAE | End MAE | MAE | P95 | Worst |
| --- | ---: | ---: | ---: | ---: | ---: |
| SenseVoice's tokens (`Transcript::coarse`) | 73.7 ms | 275.1 ms | 174.4 ms | 320.0 ms | 2015.0 ms |
| Fused with Fa-zh (`Transcript::fuse`) | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 |

The first row is the number that decides the design: 174.4 ms at the mean and
2.0 s at worst, against the 100 ms a character-level cut needs, and the
experiment measured the same thing (173.3 ms, P95 320 ms) on its own run.

The second row is zero **by construction**: `fuse` takes the aligner's times
for every spoken character and only invents a time for punctuation (none — it
sits on the boundary of the character before it). It is a regression pin, not
an accuracy result: it says fusing moves nothing, so the tolerance is whatever
Fa-zh delivers. Fa-zh's own accuracy against a human annotation has not been
measured, here or by the A/B experiment, whose reference *is* Fa-zh — the
criterion "字级时间戳与人工标注偏差不超过一百毫秒" therefore remains
unestablished, and a real recording with hand-marked character boundaries is
what would settle it.

## Fixtures

`tests/fixtures/sensevoice-raw.json` is the decoder's answer for the sample,
recorded from funasr 1.4.29 on the local ModelScope snapshot
(`generate(language="zh", use_itn=True, output_timestamp=True)`, CPU). Its
`words` and `timestamp` are the model's own and are not hand-edited.

`experiments/model-ab/work/reference.json` is Fa-zh's alignment of the same
clip, written by the experiment; the tests read it from the repository rather
than copying it, so the reference has one home.
