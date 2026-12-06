# vedit-speech

Chinese speech transcription for the vedit workflow: the model bundle, the
decoder's own output, and the character-timed transcript the review tools cut
on.

## What it does

The chain the design picked (D4, `experiments/model-ab`) is two models.
SenseVoiceSmall hears the speech and puts the punctuation in; Fa-zh aligns
that text to the sound so every character has a start and an end.

- `bundle` — the twelve files the two models are installed as, the check that
  their bytes are the mirrored bytes (`Bundle::verify`), and the error that
  names the model that is not there. A test checks the table against
  `models/manifest.toml` and against `concat-host`'s `CHINESE_SPEECH_MODELS`,
  so the three cannot drift apart.
- `frontend` — what both graphs take instead of sound: Kaldi filterbanks, the
  7/6 low frame rate splice, and `am.mvn`'s shift and scale. Its module
  documentation maps every step to the Python it was ported from.
- `session` — the two ONNX graphs on `concat-infer`, and the seam between them
  and the rest: `Models::hear`, `Models::align`, `Models::transcript`.
- `ctc` — SenseVoice's emission read two ways: the greedy text, and the forced
  alignment that gives each token its span.
- `aligner` — Fa-zh's CIF peaks read into per-character times
  (`ts_prediction_lfr6_standard`, ported).
- `sensevoice` — the decoder's output: its event tags read into language,
  emotion, event and normalisation; the spoken text left exactly as the model
  wrote it, colloquial words and punctuation included; the per-token times.
- `transcript` — that text fused with the aligner's per-character times, split
  into sentences, with the measurement of how far the times are from a
  reference.
- `candidates` — the gaps the review tools cut on: the silence between two
  sentences, the pause between two characters, and the breath an energy envelope
  hears in a hole. A derived quantity from the transcript and the envelope the
  caller measured, so it needs no model: the crate's `graphs` feature turns the
  two ONNX graphs off and `concat-api` takes it that way, which is why the API
  server answers `speech.candidates` without linking an inference runtime.

Times are milliseconds from the start of the clip, as both models report
them. Concat's document time is applied at the command that builds the edit,
not here, so nothing rounds twice. The models are Apache-2.0 and none is
shipped.

## Running it

```sh
cargo test -p vedit-speech                      # no model needed
cargo clippy -p vedit-speech --all-targets
cargo fmt -p vedit-speech -- --check
```

The models are downloaded by the app (`concat-host`'s `CHINESE_SPEECH_MODELS`),
not by this crate. To run the chain against an installed bundle:

```sh
cargo run -p vedit-speech --example zh-transcribe -- \
    --root <bundle root> --wav <16 kHz mono clip> \
    [--reference experiments/model-ab/results.json] [--verify] [--slice 3]
```

`--root` is the directory that holds `sensevoice-small/` and `fa-zh/`. The
example prints the tagged line, every token's span, every character's fused
time, the deviation against the recorded reference, and the cold-open and
hot-run timings. `--verify` hashes all twelve files first.

`examples/front-compare` is the other half: it compares this crate's front end
against a dump of FunASR's, column by column, which is how the port was
checked.

## Measurements

`experiments/model-ab/fixtures/sample.wav` is 20.000 s of Chinese read aloud,
with `呃` twice, `那个` once, and commas, a question mark and a full stop.

**The front end, against FunASR's own.** Same clip, same `am.mvn`, one
`WavFrontend` pass on each side (`fbank` and the shifted features):

| | worst \|difference\| | where | mean |
| --- | ---: | --- | ---: |
| fbank, 3 s slice | 0.000444 | row 214, column 8 | 0.0000055 |
| features, 3 s slice | 0.000064 | row 36, column 88 | 0.0000008 |
| fbank, whole clip | 0.001098 | row 1481, column 8 | 0.0000042 |
| features, whole clip | 0.000158 | row 247, column 168 | 0.0000006 |

The differences are float32 rounding and are three orders of magnitude below
the 0.08 of a logit that decides one character on this clip.

**The whole chain, on this machine.** `cargo run --example zh-transcribe`
with `--verify`, on the sample:

| | |
| --- | --- |
| twelve files hashed against the table | 3.2 s, all twelve match |
| cold open of both graphs | 2.6 s |
| SenseVoice alone | 0.85 s for the 20 s clip |
| the whole chain (hear, align, fuse) | 0.9 s |
| a second run with the sessions open | 0.83 s |
| text | 54 spoken characters, 9 punctuation, `呃` twice, `那个` once |
| bare SenseVoice times against `pipelines[0].timed_chars` | 54 of 54 within 100 ms; 53 exact, one 60 ms out |
| fused times against `reference_alignment.chars` | 54 of 54 within 50 ms, worst 20 ms |

One character differs from the recorded run: this crate reads `在` where the
A/B record has `再`. That is the dither the mirror's page describes - FunASR's
front end adds noise to every frame by default and one token of this clip is
decided by 0.08 of a logit - and the recording was made with `generate()`,
which dithers, while a Rust front end has none. The times are compared by
position, so the difference does not hide any timing.

The worst fused deviation is 20 ms, which is one upsampled Fa-zh frame: the
reference's own times are whole milliseconds truncated from that grid, so the
rest is the truncation.

**What a transcript is made of.** Both numbers below are measured by the tests
in this crate, on the recorded output of both models for that clip: the decoder
keeps the words that were said — `呃` twice, `那个` once, every punctuation
mark, all 54 spoken characters, 63 tokens in all — and its own times are not
good enough to cut on:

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
