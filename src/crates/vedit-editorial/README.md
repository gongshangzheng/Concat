# vedit-editorial

The review workflow's cut: "delete these characters", said once, and heard on
the picture, the sound and the subtitles together, as one step of undo.

This crate is pure logic. A [`Snapshot`] of the timeline, the character-timed
transcript 3.4 delivers, and a [`Selection`] go in; one `Plan` comes out — a
`Vec<Command>` for the document's own `Batch`, plus a summary of what each
command is for. Nothing here reads a file, opens a model or touches a draft: the
caller makes the batch with `commands::run`, which is where the transaction and
the single step of undo come from.

The same transcript, held against the script a person read from, gives a
comparison report instead (`script::compare`, below).

```rust
let plan = vedit_editorial::plan(&vedit_editorial::Request {
    snapshot: &snapshot,          // the timeline as it stands
    transcript: &transcript,      // characters with the time each was said
    selection: &vedit_editorial::Selection::Chars { from: 2, to: 4 },
    candidates: &[],              // read only by Selection::Candidates
})?;
let batch = plan.batch();         // one Command::Batch: one undo
```

## What a cut does

- **Cut points** land on a character's `start_ms` or `end_ms`, or on a
  candidate's `suggested` span — never inside a character.
- **Every lane it names is cut at the same ticks.** The clip a cut ends in is
  split there; the pieces the cut covers whole are removed with a ripple; the
  clip it begins in is trimmed back to it, also with a ripple. That last trim is
  what carries the whole lane, including the piece the split just minted, so the
  arithmetic comes out at exactly the cut's length on every lane.
- **A caption cue across the cut keeps the characters it has left**, and those
  characters' words are timed again over what is left of the speech. A cue the
  cut leaves nothing of goes.
- **A lane that does not cover the cut is refused by name** before a command is
  made, and so is a cut that would leave less than a frame beside it, and a
  timeline whose linkage is on (it would move the other lanes as well).

## Why no new document command

`Batch` with `SplitClips`, `RemoveClips`, `TrimClip`, `MoveClips` and
`UpdateClip` says everything a cut is, so the document's command set is
untouched: a cut is those commands, in one step. The one thing the plan has to be
careful about is that a command cannot name an id a split has not minted yet —
which is why the trim that closes the lane up comes last.

The API serves it as `editorial.cut`, a read-only method: it hands back the batch
and the caller applies it with `edit.apply`.

## The read-through

Beside the cut sits the other half of reviewing a read-aloud: the script the
person read from, held against what the transcript says was heard.

```rust
use vedit_editorial::{Kind, Limits, compare};

let report = compare(&script, &transcript, Limits::default())?;
for item in report.findings() {
    // Kind::Missing · Extra · Restarted · RepeatedInScript
    println!("{} {:?} {:?}", item.kind.word(), item.script, item.time);
}
for line in &report.summary.lines {
    println!("{line}");
}
```

- **Four kinds of finding, and the ordinary match.** Words of the script the
  voice skipped (`Missing`), words the voice said without the script (`Extra`), a
  half said twice (`Restarted`, every attempt kept, nothing decided between them),
  and a phrase the script repeats on purpose (`RepeatedInScript`) — a parallel
  clause, and never reported as something the voice added.
- **Two things it never does.** It does not rewrite the transcript (`compare`
  takes `&Transcript` and makes no call on the file system), and it does not
  invent a time: a `Missing` item has `time: None` and instead carries
  `near_before`/`near_after`, the matched stretches either side of it with the
  script span, the transcript span and the time each was heard at.
- **The alignment is the longest common subsequence** of the two said character
  streams, after a normalisation that drops whitespace and unifies full-width
  against half-width and does nothing else — no traditional/simplified, no
  homophone, no repaired character, since that is the word list's job and a guess
  made here could not be undone. Punctuation is counted in the spans and not
  aligned: the transcriber's commas are not the writer's.
- **The thresholds are arguments, not magic**: how far the two may fall out of
  step and still be the same words read slightly off, what counts as a restart, a
  deliberate repetition, the silence that separates two attempts at the same half,
  and the largest table the alignment will build (a bigger pair is refused by
  name).

`src/script/` is the module — `normal.rs` for what is compared in, `align.rs` for
the subsequence, `mod.rs` for the judgments — and `tests/script.rs` runs it on the
material in `experiments/model-ab`: the reference text as the script and the
transcript `results.json` records for the same twenty seconds, with one edit each
for the four kinds.

## The word list

The third thing beside the cut and the read-through: the terms this project
spells its own way, held against what the transcriber wrote. A transcript is a
machine's reading of a voice and it is wrong in the same places every time — a
homophone for the word that was meant, a name heard as the word it sounds like —
and the project, unlike the transcriber, knows how it spells its own names.

```rust
use vedit_editorial::vocab::{Vocabulary, apply, preselected, suggest};

let vocabulary = Vocabulary::parse("再=在\n转场=转厂\nAI=ai,Ai | case")?;
let found = suggest(&vocabulary, &transcript, Some(&snapshot))?;   // no command in it
for index in preselected(&found) {                                // what a person is shown
    println!("{} -> {} at {:?}", found[index].was, found[index].now, found[index].time);
}
let plan = apply(&snapshot, &transcript, &vocabulary, &found, &[0, 2])?;  // what they picked
let batch = plan.batch();                                         // one Batch: one undo
```

- **`suggest` is a preview and nothing else.** It produces no `Command`, opens
  no document and writes nothing. A suggestion carries where the words are in the
  transcript, when they were said, `was` and `now`, which cue says them, a
  confidence between zero and one, and one line of why.
- **The confidence is a reading of the difference, not a score.** The same glyphs
  written wide and narrow is 0.95, the same letters in another case 0.90, two
  characters or more 0.85, a replacement that changes the number of characters
  0.60, and a single character 0.35 — one syllable has a dozen homophones, and a
  word list cannot tell `在` from `再` in `在处理画面` on its own. `preselected`
  is where this crate draws its line; a caller with another one filters on the
  number itself.
- **Four things are marked instead of applied**: two suggestions over the same
  characters, the same characters matched by two terms, a replacement that
  changes the length of a cue whose words are timed, and words no cue says (or a
  cue that says them twice). `conflict` is why, `preselected` leaves them out,
  and `apply` refuses one by name even when a caller passes its index.
- **`apply` changes the subtitles and nothing else**: one `UpdateClip` per cue
  with `title` as its only patch field, several suggestions on one cue merged
  into one command, all of them in one `Batch`. The cue keeps its place, its
  length and its offset; the words keep their times, spread over the same
  speech; the transcript is read and given back byte for byte.
- **No new command for it either.** `UpdateClip` says everything a proofread is,
  and here that matters more than it does for a cut: a command that could also
  move a cue would be a command that could do something nobody asked for.

The module is `src/vocab/` — `mod.rs` for the list, the suggestions and the
batch, `place.rs` for finding a cue's words in the transcript, `cue.rs` for
rewriting a cue without moving the speech under it — and `tests/vocab.rs` runs it
on 4.1's own `zh-transcribe` take, applied and undone in a real project.

## The pace a snapshot refuses

A cut turns the transcript's milliseconds into timeline ticks by adding them to
the anchor clip's start, which is only right while that clip plays its source at
its own speed. `Snapshot::of` reads the clip's time map and refuses anything that
is not a plain 1× — a constant speed other than 1, a speed curve, a map this
build cannot read — with `Fail::NotAPlainPace`, naming the clip and the pace. It
does not degrade to a rough cut and does not guess at the mapping.

## Tests

`cargo test -p vedit-editorial` builds real projects through the command layer,
plans cuts against them, applies the batch and undoes it: the lanes, the
captions, the refusals, and one undo giving the whole timeline back.
