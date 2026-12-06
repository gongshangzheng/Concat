# vedit-editorial

The review workflow's cut: "delete these characters", said once, and heard on
the picture, the sound and the subtitles together, as one step of undo.

This crate is pure logic. A [`Snapshot`] of the timeline, the character-timed
transcript 3.4 delivers, and a [`Selection`] go in; one `Plan` comes out — a
`Vec<Command>` for the document's own `Batch`, plus a summary of what each
command is for. Nothing here reads a file, opens a model or touches a draft: the
caller makes the batch with `commands::run`, which is where the transaction and
the single step of undo come from.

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

## Tests

`cargo test -p vedit-editorial` builds real projects through the command layer,
plans cuts against them, applies the batch and undoes it: the lanes, the
captions, the refusals, and one undo giving the whole timeline back.
