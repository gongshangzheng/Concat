# vedit-audio

Voice envelopes and BGM ducking keys for the vedit workflow.

## What it does

`envelope` measures a voice in 20 ms RMS windows with a 10 ms hop.
`ducking` turns the measurement into a gain curve with attack, lookahead,
hold and release, then simplifies it with Ramer-Douglas-Peucker.
`keys` writes the remaining points as one `clearClipKeys` plus
`setClipKey` batch, so the whole ride is one undo step in Concat.
`compare` measures a keyframe BGM stem and an external sidechain stem
against the source BGM, using least-squares gain per window.

The prototype does not write a project and does not call FFmpeg's
sidechain compressor. It sends the same `setClipKey` edits a person's
automation would send.

## Commands

```sh
cargo test -p vedit-audio --profile quick
cargo build -p vedit-audio --profile quick --bin vedit-audio
bash src/crates/vedit-audio/scripts/make-fixture.sh
bash src/crates/vedit-audio/scripts/run-ducking-demo.sh
```

The demo writes under `src/target/vedit-audio-ducking`. Set
`CARGO_TARGET_DIR` to the shared target when building; never use
`/private/tmp`, because the system clears it during long builds.

## Feasibility result

The fixture is three readings of the CC0 `ruth-golding.flac` voice with
800 ms silences, 31.6 seconds long, over a synthetic pad 16 dB below the
voice. The demo creates a Concat project, imports both files, runs
`vedit-audio duck`, applies the batch through the real `edit.apply` API,
undoes and redoes it, exports the keyframe mix and the BGM stem, runs the
external `mix-ducking.mjs` sidechain pipeline, and measures both BGM
stems against the source.

The edit is one undo step:

- 44 volume keys and 45 edits (one clear plus 44 keys).
- Keys after apply 44, after undo 0, after redo 44; `one_step: true`.
- Envelope plus key generation took about 80 ms (46-80 ms across runs)
  for 31.6 seconds of audio.

The keyframe path is editable, deterministic and cheap. It is not
equivalent to the external sidechain in dynamics, and integrated
loudness hides that difference:

- Keyframes in speech: median -15.01 dB, p10 -15.03, p90 -14.98.
- External in speech: median -14.09 dB, p10 -18.12, p90 -8.06.
- Across 17 pauses, keyframe peak: median -7.10 dB, min -14.98, max 0.01.
- Across the same pauses, external peak: median 0.00 dB, min -2.42, max 0.
- Speech-frame RMS difference 4.29 dB, worst difference 22.67 dB.
- Integrated loudness: A -18.4 LUFS, B -18.4, C (unducked) -18.3.

The pause difference is a design choice, not a broken release. The
keyframe ride returns to 0 dB in pauses of 1.16 seconds and longer, to
about -7.3 or -8.6 dB in 0.48-second pauses, and stays at -15 dB in
0.17-to-0.26-second pauses because hold 250 ms plus release 450 ms is
longer than those pauses. The external compressor has no hold and
returns to about 0 dB in 0.48-second pauses and -1.0 to -2.4 dB in the
shortest ones.

A sweep over fixed depth (10 to 18 dB), hold (0 to 350 ms) and release
(100 to 600 ms) reduced the simulated all-frame RMS difference from
6.17 dB to a best of 4.01 dB, but the worst case stayed at 30.8 dB. The
external ride itself moves from p10 -18.12 dB to p90 -8.06 dB with the
speech level. A single fixed floor cannot follow that range, so tuning
the existing curve is not a substitute for a level-dependent redesign.

There is also an export-resolution defect. The 80 ms attack appears in
the export as one 11.73 dB step at 20.48 seconds, not as a ramp. An
FFmpeg probe shows the cause: `volume=...:eval=frame` evaluates once per
audio frame when the input is PCM, and `asetnsamples=n=64` restores the
ramp. The keyframe representation is fine; the export path needs that
fix (or an equivalent per-sample evaluation) before the ride is ready
for delivery.

## Listening record

The comparison artifacts are:

- `A-keyframes.mp4` and `A-bgm.wav`: the keyframe mix and its BGM stem.
- `B-external.wav` and `B-bgm.wav`: the external sidechain mix and a BGM
  stem recreated with the same fades and sidechain settings.
- `C-unducked.wav`: voice plus unducked BGM.

Listen to `A-keyframes.mp4` against `B-external.wav` at these points:

- 2.3-3.4 s, a long pause: both should return to the bed's original
  level.
- 4.5-4.8 s, a 0.26 s pause: A stays near -15 dB; B returns about 2.4 dB
  below the original bed.
- 5.9-6.4 s, a 0.48 s pause: A is still about 7 dB down; B is at the
  original level.
- 20.48 s, a speech onset: A has a measurable 11.73 dB step; B's largest
  step is 8.55 dB, at 29.12 s.

This is an objective listening guide, not a subjective panel result. No
human listener has scored A against B. The executor can measure the
trajectories and produce the files, but cannot claim what they sound
like.

## Decision

The keyframe prototype proves that Concat can carry an undoable ducking
ride, but its fixed-depth, hold-and-release dynamics do not match the
external sidechain, and the export collapses the attack. The M4 delivery
path therefore uses an external pre-rendered BGM import. The prototype
stays in the tree as the keyframe feasibility record; making it the
default would require a level-dependent depth, shorter hold/release, and
the export-resolution fix, followed by a new listening check.
