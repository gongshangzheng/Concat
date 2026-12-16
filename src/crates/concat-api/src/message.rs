// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! What crosses the API boundary: a [`Request`] in, a [`Response`] out,
//! and [`Event`]s along the way.
//!
//! All three are serde types with a fixed JSON shape, and that shape is the
//! contract: a transport is free to carry it over stdin, a socket or a
//! function call, but never to reinterpret it. Requests are tagged by
//! `method`, events by `event`, and a response is `{"result": ...}` or
//! `{"error": {"code": ..., "message": ...}}`. Fields are camelCase,
//! matching the document and the command layer, so a caller learns one
//! spelling. On a line or a socket the three travel inside the JSON-RPC 2.0
//! envelope [`crate::rpc`] describes, which adds an id to tie a response to
//! its request and nothing else.
//!
//! A method that takes longer than a caller should wait - an export - is a
//! job: the response names it at once, and everything that happens to it
//! comes back as [`Event`]s carrying that name, ending in `export.done` or
//! `export.failed`. A refusal is an [`ApiError`]: a [`ErrorCode`] a program
//! can branch on and the sentence a person would be shown.
//!
//! The edit vocabulary is the document's. [`Request::EditApply`] carries a
//! [`Command`] as the contract spells it, which `crate::wire` turns into
//! the document's own command, so every operation the window can perform
//! is one an API caller can perform, with the same clamps and the same
//! refusals.

use crate::wire::{Command, ShapeStyle, TextStyle, VideoSettings};
use concat_doc::commands as doc;
use concat_host::export::Progress;
use concat_host::media::MediaSummary;
use concat_host::templates::TemplateInfo;
use concat_host::{AppDirs, ProjectInfo};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The version of this contract. Bumped when a method's shape changes in a
/// way a caller written against the previous one would misread; adding a
/// method or an optional field does not bump it.
pub const API_VERSION: &str = "0.2";

/// What a caller asks for. One variant per method, named `area.verb`.
///
/// Every method that touches a project names it by its folder, the same
/// path [`Request::ProjectOpen`] took; the API keeps one session per folder
/// and a method on a folder that is not open is an error, not a silent
/// open, so a caller always knows what it is editing.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "method", rename_all_fields = "camelCase")]
pub enum Request {
    /// The API's version, the build behind it, and what that build
    /// serves. The one method to call first: its reply's `capabilities`
    /// names the transports and optional features this server has, so a
    /// caller knows what to ask for before it asks.
    #[serde(rename = "version")]
    Version,

    /// Creates a project folder under `location`, named `name`, and opens
    /// it. Refuses a folder that already holds a project.
    #[serde(rename = "project.create")]
    ProjectCreate {
        /// The directory the project folder is made in.
        location: String,
        /// The project's name; the folder is named after it.
        name: String,
        /// Frame and rate; 1080p at 30 when absent.
        #[serde(default)]
        video: Option<VideoSettings>,
    },
    /// Opens a project folder. Opening one already open returns its state
    /// as it stands, edits and all.
    #[serde(rename = "project.open")]
    ProjectOpen {
        /// The project folder.
        path: String,
    },
    /// Closes an open project, saving first when asked. Unsaved edits are
    /// dropped otherwise.
    #[serde(rename = "project.close")]
    ProjectClose {
        /// The project folder.
        path: String,
        /// Whether to write the document before closing.
        #[serde(default)]
        save: bool,
    },
    /// The projects this machine opened most recently, newest first.
    #[serde(rename = "project.list")]
    ProjectList,
    /// The state of an open project.
    #[serde(rename = "project.get")]
    ProjectGet {
        /// The project folder.
        path: String,
    },
    /// The document exactly as a save would write it.
    #[serde(rename = "project.document")]
    ProjectDocument {
        /// The project folder.
        path: String,
    },
    /// Writes the document to the project folder.
    #[serde(rename = "project.save")]
    ProjectSave {
        /// The project folder.
        path: String,
        /// A new name for the project, when renaming.
        #[serde(default)]
        name: Option<String>,
    },
    /// Sets the active timeline's frame and rate, as an undoable edit.
    #[serde(rename = "project.setVideo")]
    ProjectSetVideo {
        /// The project folder.
        path: String,
        /// The frame and rate.
        video: VideoSettings,
    },

    /// Applies one edit command. The command's own notes say what each
    /// does; a refusal comes back as the sentence the window would show.
    #[serde(rename = "edit.apply")]
    EditApply {
        /// The project folder.
        path: String,
        /// The edit. Boxed because a command is the largest thing a
        /// request carries; the JSON is the command as it is.
        command: Box<Command>,
    },
    /// Steps the history back one edit.
    #[serde(rename = "edit.undo")]
    EditUndo {
        /// The project folder.
        path: String,
    },
    /// Steps the history forward one edit.
    #[serde(rename = "edit.redo")]
    EditRedo {
        /// The project folder.
        path: String,
    },

    /// Reports what is inside a media file without touching any project.
    #[serde(rename = "media.probe")]
    MediaProbe {
        /// The file.
        path: String,
    },
    /// Probes a file and adds it to a project's bin: what dropping a file
    /// on the window does. A path already in the bin is a no-op.
    #[serde(rename = "media.import")]
    MediaImport {
        /// The project folder.
        path: String,
        /// The file to import.
        file: String,
    },

    /// Every effect package the build knows, with its parameters, so a
    /// caller can build a valid chain without reading a manifest.
    #[serde(rename = "catalogue.list")]
    CatalogueList {
        /// Restrict to one kind: "effect", "filter", "audio", "transition"
        /// or "generator".
        #[serde(default)]
        kind: Option<String>,
    },

    /// The template library.
    #[serde(rename = "template.list")]
    TemplateList,
    /// Makes a project from a template with every slot filled, and opens
    /// it. Every slot must be filled; a set that leaves one empty makes
    /// nothing.
    #[serde(rename = "template.instantiate")]
    TemplateInstantiate {
        /// The template bundle folder.
        template: String,
        /// The directory the project folder is made in.
        location: String,
        /// The project's name.
        name: String,
        /// The file for each slot.
        fills: Vec<Fill>,
    },
    /// Packs an open project into a new template bundle.
    #[serde(rename = "template.save")]
    TemplateSave {
        /// The project folder.
        path: String,
        /// The template's name.
        name: String,
    },

    /// Renders an open project's active timeline to a file, exactly as
    /// the window's Export does: cutouts analysed, stabilized clips'
    /// camera shake measured, titles painted, then the
    /// frame loop and the mix. Returns at once with the job's name; the
    /// render runs on its own thread and reports through [`Event`]s, ending
    /// in [`Event::ExportDone`] or [`Event::ExportFailed`]. One export runs
    /// at a time; a second is refused as [`ErrorCode::Busy`].
    #[serde(rename = "export.run")]
    ExportRun {
        /// The project folder.
        path: String,
        /// How to render it.
        #[serde(flatten)]
        spec: ExportSpec,
    },
    /// Stops a running export at its next frame. The job then ends with
    /// [`Event::ExportFailed`] carrying [`ErrorCode::Cancelled`].
    #[serde(rename = "export.cancel")]
    ExportCancel {
        /// The job [`Started`] named.
        job: String,
    },
    /// How a job stands: running and how far along, or how it ended. The
    /// same news the events carry, for a caller that was not listening
    /// when it came; the last few finished jobs are remembered.
    #[serde(rename = "export.status")]
    ExportStatus {
        /// The job [`Started`] named.
        job: String,
    },
    /// Hears what is said in one clip, with a speech model that is
    /// installed, as a job: [`Event::CaptionsProgress`] as it goes, ending
    /// in [`Event::CaptionsDone`] with what was heard or
    /// [`Event::CaptionsFailed`]. Nothing is placed yet:
    /// [`Request::CaptionsPlace`] does that, so the words can be read and
    /// corrected first. One transcription runs at a time.
    #[serde(rename = "captions.transcribe")]
    CaptionsTranscribe {
        /// The project folder.
        path: String,
        /// The clip whose sound is heard: a video or a sound clip.
        clip_id: String,
        /// The speech model's id, as the models list names it.
        model: String,
        /// The language spoken, as a code ("en", "pt"); found by ear when
        /// absent. An English-only model ignores it.
        #[serde(default)]
        language: Option<String>,
    },
    /// Puts heard words on the timeline as captions over their clip, each
    /// a title where it was said, its words timed: one undo step. Where
    /// the segments carry their words, the words are laid into captions
    /// afresh as the style's layout says - or `layout`, over it - whatever
    /// segments they came in; segments without words are placed as they
    /// are.
    #[serde(rename = "captions.place")]
    CaptionsPlace {
        /// The project folder.
        path: String,
        /// The clip the words were heard in.
        clip_id: String,
        /// What was heard, as [`Event::CaptionsDone`] gave it or corrected.
        segments: Vec<CaptionSegment>,
        /// "top", "middle" or "bottom"; bottom when absent.
        #[serde(default)]
        placement: Option<String>,
        /// "small", "medium" or "large"; medium when absent.
        #[serde(default)]
        size: Option<String>,
        /// The style, as [`Request::CaptionsStyles`] names one
        /// ("concat.classic", "concat.pop", ...); classic when absent.
        #[serde(default)]
        style: Option<String>,
        /// How the words are laid on screen, over the style's own layout;
        /// the style's when absent.
        #[serde(default)]
        layout: Option<CaptionLayoutChange>,
    },
    /// Every caption style, the built-in ones first and then those
    /// installed, each with its layout, its look - its words' looks
    /// included - and a card picturing it, for `captions.place`'s `style`.
    #[serde(rename = "captions.styles")]
    CaptionsStyles {
        /// The language the names and the cards' lines are in, by code
        /// ("fr", "pt-BR"); English when absent or when a style has none
        /// in it.
        #[serde(default)]
        language: Option<String>,
    },
    /// Puts a SubRip (`.srt`) file's subtitles on the timeline as captions
    /// where the file times them, as the window's Import subtitles does:
    /// one undo step. A file that is not UTF-8 is read as best it can be.
    #[serde(rename = "captions.import")]
    CaptionsImport {
        /// The project folder.
        path: String,
        /// The `.srt` file to read.
        file: String,
        /// "top", "middle" or "bottom"; bottom when absent.
        #[serde(default)]
        placement: Option<String>,
        /// "small", "medium" or "large"; medium when absent.
        #[serde(default)]
        size: Option<String>,
    },
    /// Every caption on the caption lanes of the timeline showing, or of
    /// one of them, in time order: each with its words, their times on the
    /// timeline and which are keywords, and the clip it was heard in.
    #[serde(rename = "captions.list")]
    CaptionsList {
        /// The project folder.
        path: String,
        /// One caption lane; every one when absent.
        #[serde(default)]
        lane_id: Option<String>,
    },
    /// A caption list's edits, in order, as one undo step: new text, a
    /// split before a word, a join with the next, a move, a keyword, a
    /// find and replace, a delete. Answers with the project and how many
    /// places a replace replaced.
    #[serde(rename = "captions.edit")]
    CaptionsEdit {
        /// The project folder.
        path: String,
        /// The edits.
        edits: Vec<CaptionEditOp>,
    },
    /// Stops the running transcription. Its job then ends with
    /// [`Event::CaptionsFailed`] carrying [`ErrorCode::Cancelled`].
    #[serde(rename = "captions.cancel")]
    CaptionsCancel {
        /// The job [`Started`] named.
        job: String,
    },
    /// A strip of `count` pictures from a video file, side by side at
    /// `height` pixels, evenly across `from`..`to` seconds of it (the whole
    /// file when absent): what a clip's body on a timeline is tiled with.
    /// A tile that will not decode takes its nearest neighbour's picture.
    #[serde(rename = "media.filmstrip")]
    MediaFilmstrip {
        /// The video file.
        file: String,
        /// Seconds into it where the strip starts; 0 when absent.
        #[serde(default)]
        from: Option<f64>,
        /// Seconds into it where the strip ends; its end when absent.
        #[serde(default)]
        to: Option<f64>,
        /// How many pictures, 1 to 60.
        count: u32,
        /// Their height in pixels, 16 to 240.
        height: u32,
    },
    /// The loudness outline of a file's sound: the lowest and highest
    /// sample in each slice of it, `per_second` slices a second, what a
    /// waveform is drawn from. Cached in the project's folder when `path`
    /// names an open project.
    #[serde(rename = "media.peaks")]
    MediaPeaks {
        /// The open project whose cache keeps the outline, if any.
        #[serde(default)]
        path: Option<String>,
        /// The file.
        file: String,
        /// Which of its sound streams, by index; the first when absent.
        #[serde(default)]
        stream: Option<u32>,
        /// Slices a second, 1 to the file's own resolution; 20 when absent.
        #[serde(default)]
        per_second: Option<f32>,
    },
    /// The project's cover as a PNG: the picture `edit.apply` `setCover`
    /// chose, the frame it names, or with none a frame early in the edit.
    /// What a projects screen's card and a phone's cover square show.
    #[serde(rename = "project.cover")]
    ProjectCover {
        /// The project folder.
        path: String,
        /// The file to write.
        output: String,
        /// Picture width; the timeline's when absent.
        #[serde(default)]
        width: Option<u32>,
        /// Picture height; the timeline's when absent.
        #[serde(default)]
        height: Option<u32>,
    },
    /// Where each title and shape is drawn, as the painter measured it:
    /// what a transform box is drawn from, so it sits on the words rather
    /// than on a guess at them. Sizes are before the clip's own scale.
    #[serde(rename = "clips.bounds")]
    ClipsBounds {
        /// The project folder.
        path: String,
    },
    /// The Stickers page: every figure card, in order, each with the look
    /// it places. A caller lays one with `edit.apply` `addShapeClip`, the
    /// card's `style` as the command's, so it lands as the window's would.
    #[serde(rename = "shapes.list")]
    ShapesList,
    /// Every speech model on offer, for hearing (captions) and for reading
    /// aloud (speech), whether each is downloaded, and the voices.
    #[serde(rename = "models.list")]
    ModelsList,
    /// Downloads one model, as a job: [`Event::ModelsProgress`] as the
    /// bytes come, ending in [`Event::ModelsDone`] or
    /// [`Event::ModelsFailed`]. One download of each kind runs at a time.
    #[serde(rename = "models.download")]
    ModelsDownload {
        /// "transcriber" (captions) or "speech".
        kind: String,
        /// The model's id, as [`Request::ModelsList`] names it.
        id: String,
    },
    /// Removes a downloaded model, unless it is in use.
    #[serde(rename = "models.delete")]
    ModelsDelete {
        /// "transcriber" or "speech".
        kind: String,
        /// The model's id.
        id: String,
    },
    /// Reads text aloud into a sound file in the project's folder, as a
    /// job: [`Event::SpeechProgress`] as it goes, ending in
    /// [`Event::SpeechDone`] with the file, or [`Event::SpeechFailed`].
    /// Nothing is placed: import the file and put it on the timeline.
    #[serde(rename = "speech.speak")]
    SpeechSpeak {
        /// The project folder, where the file lands.
        path: String,
        /// What to say.
        text: String,
        /// The speech model's id.
        model: String,
        /// The voice's id, one the model's family reads with.
        voice: i32,
        /// Speaking rate, 1.0 the voice's own; 1.0 when absent.
        #[serde(default)]
        speed: Option<f32>,
    },
    /// Stops the running reading. Its job then ends with
    /// [`Event::SpeechFailed`] carrying [`ErrorCode::Cancelled`].
    #[serde(rename = "speech.cancel")]
    SpeechCancel {
        /// The job [`Started`] named.
        job: String,
    },
    /// Where a Chinese read-aloud can be cut: the silences between two
    /// sentences, the pauses inside one, and - when `envelope` measured the
    /// sound - the breaths taken in the holes between two characters. Each
    /// candidate carries the source times it covers and the in and out points
    /// to cut for it, and no candidate crosses a sentence boundary.
    ///
    /// A read-only question, not a document command. The candidates are
    /// derived from `transcript` and `envelope` and from nothing else, so the
    /// call writes nothing, has no undo step to make, and cannot be left half
    /// done; running it twice on the same two inputs gives the same answer,
    /// field for field. The reply carries the limits that actually applied and
    /// the identity of every input for exactly that comparison.
    ///
    /// Nothing here opens a model: the transcript arrives timed, and the
    /// envelope - where there is one - arrives measured. Neither is computed
    /// by this call, which is why the answer is `Fail`-shaped and immediate
    /// rather than a job with progress.
    #[serde(rename = "speech.candidates")]
    SpeechCandidates {
        /// The project folder, whose clip `clip_id` names: its file is the
        /// source the reply's identity is read from.
        path: String,
        /// The clip whose sound the transcript covers.
        clip_id: String,
        /// What was heard, with the time of every character.
        transcript: TranscriptInput,
        /// What measured the sound, if anything did. Absent means no breath is
        /// reported: nothing measured a hole, and a guess is not a
        /// measurement.
        #[serde(default)]
        envelope: Option<EnvelopeInput>,
        /// The thresholds to use, over the defaults field by field.
        #[serde(default)]
        limits: Option<LimitsChange>,
        /// Whether to hash the source file into the reply's identity. Off by
        /// default: a four-gigabyte source would be read end to end for a
        /// digest most callers do not need.
        #[serde(default)]
        digest: bool,
    },

    /// Takes a stretch of what was said out of the timeline: the characters the
    /// selection names, the candidates it names, or everything but the
    /// characters it keeps. The picture, the sound and the subtitles are cut at
    /// the same ticks, so what is left of them still lines up; a caption cue the
    /// cut runs through keeps what is left of its words, timed again over what
    /// is left of the speech.
    ///
    /// A read-only question, like `speech.candidates`: the plan is made and
    /// handed back, and nothing is written, so there is no undo step to make.
    /// The reply is the cut as **one batch of commands**, which `edit.apply`
    /// makes as one edit and one step of undo, and a summary that says what each
    /// command is for. Two calls with the same request give the same answer
    /// while the timeline is the one the reply's identity names; a timeline that
    /// has moved since would be cut where the plan says, which is not where the
    /// person meant.
    ///
    /// A sequence whose linkage is on is refused: this call says where each lane
    /// goes itself, and a linked lane would be moved by the ripple as well.
    /// `setTimelineLinkage` turns it off.
    #[serde(rename = "editorial.cut")]
    EditorialCut {
        /// The project folder.
        path: String,
        /// The clip the transcript was made from: its start is where the
        /// transcript's clock zero sits, and the cut is clipped to what the clip
        /// plays.
        clip_id: String,
        /// What was heard, with the time of every character.
        transcript: TranscriptInput,
        /// What to take out.
        select: EditorialSelect,
        /// Tracks to cut with the picture, over the ones the project already
        /// ties to it: a second voice track, a read-aloud laid under the
        /// picture. A caption lane is read as one whether it is named or not,
        /// and every other track is left alone.
        #[serde(default)]
        lanes: Option<Vec<String>>,
        /// The thresholds `select`'s candidates are read with, over the defaults
        /// field by field. Not read for the other two selections.
        #[serde(default)]
        limits: Option<LimitsChange>,
        /// What measured the sound, when the candidates are asked for breaths.
        #[serde(default)]
        envelope: Option<EnvelopeInput>,
    },

    /// A project's review notes: what a person watching the picture wrote
    /// down - a time on the timeline, what is wrong there, optionally a
    /// screenshot of the frame and the file it is about - and whether each one
    /// has been dealt with.
    ///
    /// The notes are a **sidecar**, not part of the document: they live in
    /// `review.json` in the project's own folder, `project.save` does not carry
    /// them into the document, an undo does not touch them and no edit does.
    /// Every change is written through as it is made, so a note written here is
    /// a note the next session reads back with the same id.
    ///
    /// `op` says what to do: `add` needs `note`, `update` needs `id` and
    /// `patch`, `done` and `reopen` need `id`, and `list` needs nothing else.
    /// The reply is every note as it stands, sorted by `at`; the id that
    /// changed, when one did; and - on every op - the notes that point at
    /// material which is not there any more, by note and by media.
    ///
    /// A note may name a file in the project's bin ([`ReviewMediaInput`]): the
    /// reply says which notes point at a media the bin has lost, or at a file
    /// that is gone from disk, so a reviewer can be told before the picture is
    /// looked for. The bin has to be the project's, so the project has to be
    /// open.
    #[serde(rename = "review.notes")]
    ReviewNotes {
        /// The project folder.
        path: String,
        /// What to do: `add`, `list`, `update`, `done` or `reopen`.
        op: String,
        /// The note to add, for `op: "add"`.
        #[serde(default)]
        note: Option<ReviewNoteDraft>,
        /// The note to change, for `op: "update"`, `"done"` and `"reopen"`.
        #[serde(default)]
        id: Option<String>,
        /// What to change about it, for `op: "update"`.
        #[serde(default)]
        patch: Option<ReviewNotePatch>,
    },

    /// The script against the recording: what the read-through says the voice
    /// skipped, what the voice said that the script does not, the halves begun
    /// again, and the phrases the script repeats on purpose.
    ///
    /// A read-only question, like `speech.candidates` and `editorial.cut`: the
    /// answer is a report and nothing is written, so there is no undo step to
    /// make and no document that can be left half changed. `script` is the
    /// read-through copy as plain text - one paragraph or many, line breaks and
    /// punctuation and all - and `transcript` is what was heard, character by
    /// character timed.
    ///
    /// The two texts are lined up by character, not by word: Chinese has no
    /// spaces to split on. Before they are, the whitespace is dropped from both
    /// and full-width is read as half-width, and nothing else about the text is
    /// rewritten - no homophone is repaired and no character guessed at - so a
    /// finding is always quoted back as it was typed. Punctuation is kept in the
    /// quote and left out of the alignment, because a comma a writer typed is not
    /// a comma a voice made.
    ///
    /// **A finding about the script has no time of its own.** Words nobody said
    /// have no milliseconds, and inventing one would put a cut in the wrong
    /// place: a `missing` item carries its place in the script and the two
    /// stretches that did match either side of it, with the times those were
    /// heard at, and its `time` is absent. Every other kind was heard, twice or
    /// once, and carries its own.
    ///
    /// The request names a clip because the report's times are on that clip's
    /// clock, and because the clip's pace is what makes a millisecond of the
    /// recording a millisecond of the timeline: a clip that does not play at 1×
    /// is refused by name rather than compared against a clock that moved.
    #[serde(rename = "script.compare")]
    ScriptCompare {
        /// The project folder.
        path: String,
        /// The clip the transcript was made from: the clip the report's times are
        /// counted from, and the clip whose pace the comparison is valid at.
        clip_id: String,
        /// What was heard, with the time of every character.
        transcript: TranscriptInput,
        /// The script the voice read from, as typed: every line, every comma.
        script: String,
        /// The thresholds the comparison is judged by, over the defaults field by
        /// field; the reply says which values actually applied.
        #[serde(default)]
        limits: Option<ScriptLimitsChange>,
    },

    /// The places a project's word list thinks the transcript spelled wrong: a
    /// homophone for the word that was meant, a name heard as the word it sounds
    /// like, an acronym typed in the wrong case.
    ///
    /// `vocabulary` is the list as text, one term to a line - the one shape this
    /// method takes, and exactly what a word list file holds: `correct=variant,variant`,
    /// `#` beginning a comment, a blank line for nothing, and `| case` on a term
    /// whose letters' case is part of the word. A line that is not a term, or one
    /// that spells a word the list already spells, is refused by name with its
    /// line number, and nothing is suggested from a list that was not accepted.
    ///
    /// A read-only question too: no command is made and nothing is written. Every
    /// suggestion carries where it is in the transcript, when it was said, what is
    /// written there now and what the list would write instead, how sure the list
    /// is and why - and `preselected`, which says whether this build would tick
    /// its box: only an unmarked suggestion at or above the crate's own confidence
    /// is ticked, so a one-character hit is offered at 0.35 and left to a person.
    ///
    /// `path` and `clipId` name the timeline the answer is made against, and that
    /// timeline's snapshot is always read: the clip has to be one of the
    /// project's and to play at 1×, because the times are the recording's and a
    /// subtitle rewrite aimed at a clip that moved under them lands on the wrong
    /// words. `snapshot` says what the suggestions are placed against: with it, a
    /// suggestion a cue says is given that cue and its characters, and one no cue
    /// says - or one a cue says twice - is marked as a conflict rather than left
    /// to look applicable; without it the words are previewed alone, `cue` is
    /// absent on every one of them, and nothing is marked for the lack of a
    /// timeline to place them in.
    #[serde(rename = "vocab.suggest")]
    VocabSuggest {
        /// The project folder.
        path: String,
        /// The clip the transcript was made from: the clip the suggestions' times
        /// are counted from, and the clip whose pace the answer is valid at.
        clip_id: String,
        /// What was heard, with the time of every character.
        transcript: TranscriptInput,
        /// The word list, as text: one term to a line, as a word list file has
        /// them.
        vocabulary: String,
        /// Whether to place every suggestion in the timeline's cues: `true` for a
        /// subtitle proofread, `false` for a preview of the words alone; `false`
        /// when absent.
        #[serde(default)]
        snapshot: bool,
    },

    /// Holds the picture a video or image clip shows at `time`: the clip
    /// is split there and the still laid between its halves, the rest of
    /// its lane moved on by the hold - one undo step. A video's frame is
    /// written into the project's cache first. In the reply's view, the
    /// hold is the clip on that lane that starts at `time`.
    #[serde(rename = "clips.freeze")]
    ClipsFreeze {
        /// The project folder.
        path: String,
        /// The video or image clip.
        clip_id: String,
        /// The timeline instant to hold, in seconds; strictly inside the
        /// clip.
        time: f64,
        /// How long the hold lasts, in seconds; 1 when absent.
        #[serde(default)]
        duration: Option<f64>,
    },
    /// Points a clip at another file, probed the way an import is: the
    /// clip keeps its place, length, effects and look, and shows the new
    /// file from the same in-point (or from its start, when the new file is
    /// shorter than that) - one undo step.
    #[serde(rename = "clips.replace")]
    ClipsReplace {
        /// The project folder.
        path: String,
        /// The clip.
        clip_id: String,
        /// The new file.
        file: String,
    },
    /// Writes the span a video or sound clip shows of its file backwards,
    /// into the project's cache, as a job: [`Event::ReverseProgress`] as it
    /// goes, ending in [`Event::ReverseDone`] or [`Event::ReverseFailed`].
    /// The clip is not touched yet: [`Request::ClipsUseReversed`] points it
    /// at the copy. The file imported is never changed, and a span written
    /// before is found again rather than written twice. One reverse runs
    /// at a time.
    #[serde(rename = "clips.reverse")]
    ClipsReverse {
        /// The project folder.
        path: String,
        /// The video or sound clip.
        clip_id: String,
    },
    /// Points a clip at the reversed copy [`Event::ReverseDone`] named, its
    /// in-point at the copy's start: one undo step. Refused when the clip
    /// has moved on its file since the reverse began - the copy then covers
    /// a span the clip no longer shows, and the reverse is asked again.
    #[serde(rename = "clips.useReversed")]
    ClipsUseReversed {
        /// The project folder.
        path: String,
        /// The clip the reverse was asked for.
        clip_id: String,
        /// The copy, as [`Event::ReverseDone`] gave it.
        file: String,
        /// The in-point the copy was written from, as the event gave it.
        source_start: f64,
        /// The seconds of file the copy covers, as the event gave it.
        covered: f64,
    },
    /// Stops the running reverse. Its job then ends with
    /// [`Event::ReverseFailed`] carrying [`ErrorCode::Cancelled`].
    #[serde(rename = "reverse.cancel")]
    ReverseCancel {
        /// The job [`Started`] named.
        job: String,
    },

    /// Composites the true frame at one instant. Written as a PNG to
    /// `output` when there is one, and handed back inline as a
    /// [`Picture`] otherwise, for a caller on the far side of a socket.
    #[serde(rename = "preview.frame")]
    PreviewFrame {
        /// The project folder.
        path: String,
        /// The timeline instant, in seconds.
        time: f64,
        /// The file to write; absent means the picture comes back inline.
        #[serde(default)]
        output: Option<String>,
        /// Frame width; the timeline's when absent.
        #[serde(default)]
        width: Option<u32>,
        /// Frame height; the timeline's when absent.
        #[serde(default)]
        height: Option<u32>,
    },

    /// Runs the videodub pipeline on a local media file or an http(s) URL as a
    /// job: [`Event::DubProgress`] as stages advance, ending in
    /// [`Event::DubDone`] with the summary paths, or [`Event::DubFailed`].
    /// Only one dubbing job runs at a time; a second is refused with `Busy`.
    /// All options are optional and default to `dub.py run`'s own defaults.
    #[serde(rename = "dub.run")]
    DubRun {
        /// Local media path or http(s) URL to dub.
        source: String,
        /// Working root; `<app data>/dubbing` when absent.
        #[serde(default)]
        work_root: Option<String>,
        /// Existing run directory to resume, confined under `workRoot`; a new
        /// directory is made each run when absent.
        #[serde(default)]
        resume_workdir: Option<String>,
        /// IndexTTS target language code (`ZH`, `EN`, `JA`, `ES`, `AR`);
        /// `ZH` when absent.
        #[serde(default)]
        lang: Option<String>,
        /// Force the source language for ASR (e.g. `en`); auto when absent.
        #[serde(default)]
        src_lang: Option<String>,
        /// faster-whisper ASR model name; the tool's default when absent.
        #[serde(default)]
        asr_model: Option<String>,
        /// Emotion prompt strength 0..1; the tool's default when absent.
        #[serde(default)]
        emo_alpha: Option<f64>,
        /// Background music gain 0..1; 0.45 when absent.
        #[serde(default)]
        bgm_gain: Option<f64>,
        /// Skip Demucs separation and use the voice only; false when absent.
        #[serde(default)]
        no_bgm: Option<bool>,
        /// Burn Chinese subtitles into the video; false when absent.
        #[serde(default)]
        burn_sub: Option<bool>,
        /// Burned subtitle layout: `overlay` (default) or `bar` (a black bar
        /// below the picture with single-line cues drawn inside it).
        #[serde(default)]
        subtitle_layout: Option<String>,
        /// Browser to load yt-dlp cookies from (e.g. `chrome`, `edge`).
        #[serde(default)]
        cookies_from_browser: Option<String>,
        /// Seconds of frame used for the cover; the tool's default when absent.
        #[serde(default)]
        cover_time: Option<f64>,
        /// Cover theme: `editorial-dark`, `clean-light`, `tech-grid` or
        /// `warm-card`; `tech-grid` when absent.
        #[serde(default)]
        cover_theme: Option<String>,
        /// Cover aspect ratios from `4:3`, `3:4`, `16:9`, `9:16`; the tool's
        /// defaults when absent.
        #[serde(default)]
        cover_ratios: Option<Vec<String>>,
        /// Skip title, description and cover generation; false when absent.
        #[serde(default)]
        no_materials: Option<bool>,
        /// Skip the LLM segment repair stage; false when absent.
        #[serde(default)]
        no_segment_fix: Option<bool>,
        /// Stages to force re-running, from `fetch`, `asr`, `fix`, `translate`,
        /// `tts`, `assemble`, `mux`, `materials`; none when absent.
        #[serde(default)]
        force_stage: Option<Vec<String>>,
        /// Ignore all caches and rerun everything; false when absent.
        #[serde(default)]
        force: Option<bool>,
        /// Cut long internal silences from the voice track and remap subtitles;
        /// false when absent.
        #[serde(default)]
        trim_silence: Option<bool>,
        /// Voice-track silence threshold in dBFS (`-80..=0`, default -40).
        #[serde(default)]
        silence_db: Option<f64>,
        /// Minimum silence length in seconds to cut (`0.1..=60`, default 1.0).
        #[serde(default)]
        silence_min: Option<f64>,
        /// Seconds kept around each cut (`0..=5`, default 0.15).
        #[serde(default)]
        silence_margin: Option<f64>,
        /// Only synthesize the first N speech segments.
        #[serde(default)]
        max_segments: Option<u32>,
        /// Maximum download height; 1080 when absent.
        #[serde(default)]
        max_height: Option<u32>,
    },
    /// Stops a running dubbing job by name. Its job ends with
    /// [`Event::DubFailed`] carrying [`ErrorCode::Cancelled`].
    #[serde(rename = "dub.cancel")]
    DubCancel {
        /// The job [`Started`] named.
        job: String,
    },
    /// Writes `publish.json` for a finished dubbing work directory, synchronously.
    #[serde(rename = "dub.bundle")]
    DubBundle {
        /// The dubbing work directory produced by `dub.run`.
        workdir: String,
    },
}

/// One template slot and the file that takes it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fill {
    /// The placeholder's media id in the template.
    pub media_id: String,
    /// The file to put there; probed on the way in.
    pub file: String,
}

/// How an export is rendered. Everything but the output is optional and
/// defaults to what the window's sheet defaults to.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSpec {
    /// The file to write.
    pub output: String,
    /// Constant rate factor; lower is better and bigger. 20 when absent.
    #[serde(default)]
    pub crf: Option<u8>,
    /// The x264 preset name. "medium" when absent.
    #[serde(default)]
    pub preset: Option<String>,
    /// Output width; the timeline's when absent.
    #[serde(default)]
    pub width: Option<u32>,
    /// Output height; the timeline's when absent.
    #[serde(default)]
    pub height: Option<u32>,
    /// Frame rate numerator; the timeline's when absent.
    #[serde(default)]
    pub rate_num: Option<i64>,
    /// Frame rate denominator; the timeline's when absent.
    #[serde(default)]
    pub rate_den: Option<i64>,
    /// "h264", "hevc" or "av1". H.264 when absent - HEVC for an HDR file,
    /// which H.264 does not carry.
    #[serde(default)]
    pub codec: Option<String>,
    /// Ten bits a channel. Eight when absent.
    #[serde(default)]
    pub ten_bit: Option<bool>,
    /// "limited" (16-235, what every player and YouTube expect) or "full"
    /// (0-255, for screen content bound for a PC player that reads the
    /// tag). Limited when absent.
    /// https://github.com/jub0t/Concat/issues/103
    #[serde(default)]
    pub color_range: Option<String>,
    /// For an HDR timeline: written as HDR, its own HLG or PQ in ten bits
    /// (true, the default), or tone-mapped to SDR (false). Nothing for an
    /// SDR timeline.
    #[serde(default)]
    pub hdr: Option<bool>,
}

/// The project as it stands after a change: the document in its file's
/// form, whether there is something to undo or redo, the settings, and
/// the id a creating command made.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct EditorView {
    /// The whole document, as its file writes it.
    pub project: Value,
    /// Whether there is something to undo.
    pub can_undo: bool,
    /// Whether there is something to redo.
    pub can_redo: bool,
    /// The project's name and the frame of the timeline showing.
    pub settings: SettingsView,
    /// The id a creating command minted, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_id: Option<String>,
}

impl EditorView {
    /// The document the view carries, read as its file is read.
    pub fn document(&self) -> Result<concat_doc::Document<concat_doc::model::Model>, String> {
        concat_doc::file::read(self.project.to_string().as_bytes())
            .map(|opened| opened.document)
            .map_err(|error| error.to_string())
    }
}

/// The session's settings, as a caller reads them.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    /// Project name.
    pub name: String,
    /// Output width in pixels.
    pub width: u32,
    /// Output height in pixels.
    pub height: u32,
    /// Frame rate numerator.
    pub rate_num: i64,
    /// Frame rate denominator.
    pub rate_den: i64,
}

/// One caption, as [`Request::CaptionsList`] lists it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionInfo {
    /// The caption: a text clip.
    pub id: String,
    /// Its caption lane.
    pub lane_id: String,
    /// Seconds on the timeline.
    pub start: f64,
    /// Seconds on the timeline.
    pub end: f64,
    /// What it says.
    pub text: String,
    /// Its words as whitespace parts them, counted from zero as
    /// `captions.edit` counts them.
    pub words: Vec<CaptionWordInfo>,
    /// The clip it was heard in, which it moves, trims and splits with;
    /// absent for one placed by hand, from a script or from a file.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub heard_in: Option<String>,
}

/// One word of a caption.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionWordInfo {
    /// The word, with the punctuation that touches it.
    pub text: String,
    /// Seconds on the timeline where it starts being said, where known.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub start: Option<f64>,
    /// Seconds on the timeline where it has been said, where known.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub end: Option<f64>,
    /// Drawn in its caption's keyword look.
    pub keyword: bool,
}

/// One edit of [`Request::CaptionsEdit`]. Words are counted from zero as
/// [`CaptionInfo::words`] lists them.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum CaptionEditOp {
    /// New words for a caption, each word keeping its time where the
    /// words are as many as before, and each word still there otherwise.
    SetText {
        /// The caption.
        id: String,
        /// Its words; not blank.
        text: String,
    },
    /// The caption cut in two before a word: the second part starts where
    /// that word is said.
    Split {
        /// The caption.
        id: String,
        /// The word the second part starts with; not the first.
        at_word: usize,
    },
    /// The caption joined with the next on its lane.
    Merge {
        /// The first caption.
        id: String,
    },
    /// Captions moved along their lanes; a caption moved is placed by
    /// hand, and no longer moves with the clip it was heard in.
    Shift {
        /// The captions.
        ids: Vec<String>,
        /// Seconds; later above zero.
        seconds: f64,
    },
    /// A word marked as a keyword, or not.
    SetKeyword {
        /// The caption.
        id: String,
        /// The word.
        word: usize,
        /// A keyword.
        on: bool,
    },
    /// `find` replaced by `with` in every caption, or those of one lane.
    Replace {
        /// What to find; not empty.
        find: String,
        /// What to put in its place.
        with: String,
        /// Upper and lower case told apart.
        #[serde(default)]
        match_case: bool,
        /// Only where it is a whole word.
        #[serde(default)]
        whole_word: bool,
        /// One caption lane; every one when absent.
        #[serde(default)]
        lane_id: Option<String>,
    },
    /// Captions taken away.
    Delete {
        /// The captions.
        ids: Vec<String>,
    },
}

/// [`Request::CaptionsEdit`]'s answer: the project, and how many places
/// its replaces replaced.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CaptionsEdited {
    /// The project after the edits.
    #[serde(flatten)]
    pub view: EditorView,
    /// How many places the edits' replaces replaced; zero without one.
    pub replaced: usize,
}

/// What a request hands back. Serialised as the payload alone: the variant
/// is implied by the method, so a caller that sent `project.get` reads an
/// editor view and nothing wraps it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Serialize)]
#[serde(untagged)]
pub enum Reply {
    /// [`Request::Version`].
    Version(VersionInfo),
    /// The project after a change, or as it stands.
    View(Box<EditorView>),
    /// [`Request::ProjectList`].
    Projects(Vec<ProjectInfo>),
    /// [`Request::ProjectDocument`].
    Document(Value),
    /// [`Request::MediaProbe`].
    Media(MediaSummary),
    /// [`Request::CatalogueList`].
    Packages(Vec<PackageInfo>),
    /// [`Request::TemplateList`].
    Templates(Vec<TemplateInfo>),
    /// [`Request::TemplateSave`].
    Template(TemplateInfo),
    /// [`Request::ExportRun`]: the job that is now running.
    Started(Started),
    /// [`Request::ExportStatus`].
    Job(JobStatus),
    /// [`Request::PreviewFrame`] with an output: the file written.
    Written(Written),
    /// [`Request::PreviewFrame`] without one: the picture itself.
    Picture(Picture),
    /// Methods with nothing to say beyond having worked.
    Done(Done),
    /// [`Request::ModelsList`].
    Models(ModelsInfo),
    /// [`Request::ShapesList`].
    Shapes(Vec<ShapeCard>),
    /// [`Request::CaptionsStyles`].
    CaptionStyles(Vec<CaptionStyleInfo>),
    /// [`Request::ClipsBounds`].
    Bounds(Vec<ClipBounds>),
    /// [`Request::MediaPeaks`].
    Peaks(PeaksInfo),
    /// [`Request::CaptionsList`].
    Captions(Vec<CaptionInfo>),
    /// [`Request::CaptionsEdit`].
    CaptionsEdited(Box<CaptionsEdited>),
    /// [`Request::SpeechCandidates`].
    Candidates(Box<CandidatesReport>),
    /// [`Request::EditorialCut`]: the cut as one batch, and what it does.
    Editorial(Box<EditorialPlan>),
    /// [`Request::ReviewNotes`]: every note as it stands, the one that changed,
    /// and the notes whose material has gone.
    Review(ReviewReport),
    /// [`Request::ScriptCompare`]: the read-through, stretch by stretch.
    Script(Box<ScriptReport>),
    /// [`Request::VocabSuggest`]: what the word list would rewrite, and where.
    Vocabulary(Box<VocabularySuggestions>),
}

/// One title's or shape's painted block, in fractions of the frame, before
/// the clip's scale, stretch and turn - the caller applies its placement,
/// keyed or live, as the compositor does.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipBounds {
    /// The text or shape clip.
    pub clip_id: String,
    /// The block's width, a fraction of the frame's width.
    pub width: f64,
    /// The block's height, a fraction of the frame's height.
    pub height: f64,
    /// Where the block's centre sits from the clip's position, a fraction
    /// of the frame's width: zero for a centred title, half a block for
    /// one aligned left. It scales and turns with the clip.
    pub offset_x: f64,
    /// The same down the frame, a fraction of its height.
    pub offset_y: f64,
}

/// One card on the Stickers page.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapeCard {
    /// The card's id, stable: what `ShapeStyle` names as a preset.
    pub id: String,
    /// The look the card places, for `addShapeClip`'s `style`.
    pub style: ShapeStyle,
}

/// A sound's loudness outline: one slice each `1 / per_second` seconds.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeaksInfo {
    /// The lowest sample in each slice, in -1..0.
    pub min: Vec<f32>,
    /// The highest sample in each slice, in 0..1.
    pub max: Vec<f32>,
    /// Slices a second.
    pub per_second: f32,
}

/// The speech models and voices on offer.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelsInfo {
    /// Models that hear speech, for captions.
    pub transcribers: Vec<ModelInfo>,
    /// Models that read text aloud.
    pub speech: Vec<ModelInfo>,
    /// The voices the speech models read with.
    pub voices: Vec<VoiceItem>,
}

/// One speech model.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    /// The id to download, delete and run it by.
    pub id: String,
    /// Its name, for a person.
    pub label: String,
    /// One line on what it trades away.
    pub blurb: String,
    /// The family of voices it reads with: "chatterbox" or "system"; empty
    /// for a transcriber.
    pub family: String,
    /// Whether it understands English alone (transcribers).
    pub english_only: bool,
    /// About how much it downloads, in bytes.
    pub size_bytes: u64,
    /// Whether it is on this machine and ready.
    pub downloaded: bool,
}

/// One voice a speech model reads with.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceItem {
    /// The id [`Request::SpeechSpeak`] takes.
    pub id: i32,
    /// Its name.
    pub name: String,
    /// The family of models that read with it.
    pub family: String,
}

/// The build and the contract it speaks.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    /// [`API_VERSION`].
    pub api_version: String,
    /// The Concat build.
    pub concat: String,
    /// Where this machine keeps recents, templates and models.
    pub dirs: Dirs,
    /// What this build serves, as names a caller tests for membership:
    /// what the API itself provides in every build, `events`, and what
    /// only some builds do, `gpu` when frames composite on one; then what
    /// the transport around it adds, `json-rpc` and `unix-socket` for
    /// each of the socket transports listening. A name absent from
    /// the list is not served, whatever the build; a name added later is
    /// not a version bump, so a caller ignores names it does not know.
    pub capabilities: Vec<String>,
}

/// The app's directories, as paths.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dirs {
    /// Small state: recents, settings, the template library.
    pub config: String,
    /// Large state: downloaded models, painted titles.
    pub data: String,
}

impl From<&AppDirs> for Dirs {
    fn from(dirs: &AppDirs) -> Self {
        Dirs {
            config: dirs.config.to_string_lossy().into_owned(),
            data: dirs.data.to_string_lossy().into_owned(),
        }
    }
}

/// A file the API wrote.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Written {
    /// The file's path.
    pub path: String,
    /// Its picture size.
    pub width: u32,
    /// Its picture size.
    pub height: u32,
}

/// A job the API has begun. Every event about it carries `job`.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    /// The job's name, unique for the life of the API: "j1", "j2", ...
    pub job: String,
    /// The project it works on.
    pub path: String,
    /// The file it will write.
    pub output: String,
}

/// One stretch of speech heard in a clip: seconds into the clip's own
/// sound, and the words.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionSegment {
    /// Seconds into the clip's sound where it starts.
    pub start: f64,
    /// Seconds into the clip's sound where it ends.
    pub end: f64,
    /// What was said.
    pub text: String,
    /// Its words, each timed, where they were heard; absent where not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<Vec<CaptionWord>>,
}

/// One word heard: seconds into the clip's own sound, and the word with
/// the punctuation after it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionWord {
    /// Seconds into the clip's sound where it starts.
    pub start: f64,
    /// Seconds into the clip's sound where it ends.
    pub end: f64,
    /// The word.
    pub text: String,
    /// A word that matters more than the rest, drawn in its style's
    /// keyword look.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keyword: bool,
}

/// How captions are laid on screen, over a style's own layout: each field
/// left out is the style's.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CaptionLayoutChange {
    /// Characters a line holds, about.
    #[serde(default)]
    pub chars_per_line: Option<u32>,
    /// Lines a screen holds.
    #[serde(default)]
    pub lines_per_screen: Option<u32>,
    /// Words a line holds; zero for as many as fit.
    #[serde(default)]
    pub words_per_line: Option<u32>,
}

/// A caption style's layout: how its words are laid on screen.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionLayoutInfo {
    /// Characters a line holds, about.
    pub chars_per_line: u32,
    /// Lines a screen holds.
    pub lines_per_screen: u32,
    /// Words a line holds; absent for as many as fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words_per_line: Option<u32>,
    /// Seconds a screen stays up at the most.
    pub max_seconds: f64,
}

/// One caption style: [`Request::CaptionsStyles`]'s reply.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionStyleInfo {
    /// What `captions.place` asks for it by, as "concat.classic".
    pub id: String,
    /// Its name in the language asked for.
    pub name: String,
    /// The key its name is translated under, for a style that ships with
    /// the app, as "captionStyle.classic".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_key: Option<String>,
    /// How it lays words on screen.
    pub layout: CaptionLayoutInfo,
    /// The look at the medium size: font, size, weight, colour, outline,
    /// shadow, plate and its words' looks. It has no words.
    pub look: TextStyle,
    /// The line its card shows, saying what the style does, in the
    /// language asked for.
    pub sample: String,
    /// A card picturing it - its line, one word said, on a dark ground -
    /// as the path of a PNG; absent where it could not be painted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    /// The card playing the line word by word, a frame per word said, for
    /// a card that moves while it is pointed at or pressed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<CaptionCardFrame>,
    /// How a word comes in as it is said, for a style whose words move:
    /// "pop", "bounce", "rise" or "fade".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<String>,
    /// How long that move takes, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_seconds: Option<f64>,
}

/// One word said on a caption style's card.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionCardFrame {
    /// The caption as the word is said, as the path of a PNG: all of it,
    /// or for a style whose words move, all of it but that word.
    pub base: String,
    /// For a style whose words move, the word alone on a clear card, as
    /// the path of a PNG, to move over `base` as the style's motion does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word: Option<String>,
    /// The word's box on the card as fractions of it: x, y, width, height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<[f64; 4]>,
}

/// Where a job is in its life.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum JobState {
    /// Still working.
    Running,
    /// Wrote its file.
    Done,
    /// Stopped by [`Request::ExportCancel`].
    Cancelled,
    /// Ended without its file; `error` says why.
    Failed,
}

/// How one job stands: [`Request::ExportStatus`]'s reply.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStatus {
    /// The job's name.
    pub job: String,
    /// The project it works on.
    pub path: String,
    /// The file it writes.
    pub output: String,
    /// Running, or how it ended.
    pub state: JobState,
    /// What it is doing: "cutout" while masks are found, "stabilize" while
    /// shake is measured, then "rendering", "mixing audio" and "muxing";
    /// "rendering in software" when the hardware encoder stopped part way
    /// and the video is rendered again from its first frame on the CPU.
    /// Absent until it has said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// Frames rendered, in the video stage.
    pub frame: i64,
    /// Frames in all, in the video stage; 0 until known.
    pub total: i64,
    /// How far along the current stage is, `0..=1`; 1 once done.
    pub fraction: f64,
    /// The written file's picture size, once done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// The written file's picture size, once done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Why it failed, or that it was cancelled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ApiError>,
}

impl JobStatus {
    /// A job that has just begun.
    pub fn running(job: &str, path: &str, output: &str) -> JobStatus {
        JobStatus {
            job: job.to_owned(),
            path: path.to_owned(),
            output: output.to_owned(),
            state: JobState::Running,
            stage: None,
            frame: 0,
            total: 0,
            fraction: 0.0,
            width: None,
            height: None,
            error: None,
        }
    }
}

/// A frame handed back without touching the disk.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Picture {
    /// Its picture size.
    pub width: u32,
    /// Its picture size.
    pub height: u32,
    /// The PNG, base64 in the standard alphabet with padding.
    pub png: String,
}

/// The empty reply, an object so every reply is one.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct Done {}

/// One effect package, as a caller building a chain needs it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageInfo {
    /// The id a clip's chain stores, `author.name`.
    pub id: String,
    /// What the catalogue card says.
    pub name: String,
    /// "effect", "filter", "audio", "transition" or "generator".
    pub kind: String,
    /// The shelf the card sits on.
    pub category: String,
    /// A sentence about it.
    pub description: String,
    /// The parameter the simple view shows as the one slider, if any.
    pub intensity: Option<String>,
    /// The knobs, in the order the inspector shows them.
    pub params: Vec<ParamInfo>,
}

/// One parameter of a package.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParamInfo {
    /// The key a chain entry's `params` stores it under.
    pub key: String,
    /// What the control is labelled.
    pub label: String,
    /// "float", "int", "bool", "enum", "color" or "point".
    #[serde(rename = "type")]
    pub kind: String,
    /// Lowest value.
    pub min: f64,
    /// Highest value.
    pub max: f64,
    /// The value an untouched control means.
    pub default: f64,
    /// Slider increment; 0 means continuous.
    pub step: f64,
    /// Displayed after the number.
    pub unit: String,
    /// Whether the control can carry keyframes.
    pub animate: bool,
    /// For "enum": the values the document may hold.
    pub values: Vec<f64>,
    /// For "enum": what each value is called, in `values` order.
    pub labels: Vec<String>,
}

/// Why a request has no reply, as a program reads it. The JSON-RPC number
/// each maps to is [`ErrorCode::number`].
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorCode {
    /// The line was not JSON.
    Parse,
    /// The JSON was not a request: an unknown method, a missing or
    /// ill-typed field, a value out of range.
    Invalid,
    /// The project named is not open; open it first.
    NotOpen,
    /// A job, template or package named does not exist.
    NotFound,
    /// The edit layer said no. The message is the sentence the window
    /// would show, and the state is as it was.
    Refused,
    /// A one-at-a-time job is already running.
    Busy,
    /// The job was stopped by [`Request::ExportCancel`].
    Cancelled,
    /// The transport wanted a token and did not get the right one. Never
    /// raised by the API itself.
    Unauthorized,
    /// Everything else: a file that could not be read or written, a decode
    /// that failed, a model that did not download.
    Failed,
}

impl ErrorCode {
    /// The code's JSON-RPC 2.0 number: the standard ones for the standard
    /// meanings, and server-defined ones (-32000 downwards) for the rest.
    pub fn number(self) -> i64 {
        match self {
            ErrorCode::Parse => -32700,
            ErrorCode::Invalid => -32600,
            ErrorCode::Failed => -32000,
            ErrorCode::NotOpen => -32001,
            ErrorCode::NotFound => -32002,
            ErrorCode::Refused => -32003,
            ErrorCode::Busy => -32004,
            ErrorCode::Cancelled => -32005,
            ErrorCode::Unauthorized => -32006,
        }
    }
}

/// A refusal: what kind, and the sentence a person would be shown.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    /// What kind of refusal.
    pub code: ErrorCode,
    /// The sentence.
    pub message: String,
}

impl ApiError {
    /// An error of `code` saying `message`.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> ApiError {
        ApiError {
            code,
            message: message.into(),
        }
    }

    /// [`ErrorCode::Invalid`].
    pub fn invalid(message: impl Into<String>) -> ApiError {
        ApiError::new(ErrorCode::Invalid, message)
    }

    /// [`ErrorCode::Failed`].
    pub fn failed(message: impl Into<String>) -> ApiError {
        ApiError::new(ErrorCode::Failed, message)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}

/// A request's outcome. `{"result": ...}` when it worked, `{"error":
/// {"code": ..., "message": ...}}` when it did not.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::large_enum_variant)]
pub enum Response {
    /// The reply.
    Result(Reply),
    /// Why there is none.
    Error(ApiError),
}

impl From<Result<Reply, ApiError>> for Response {
    fn from(result: Result<Reply, ApiError>) -> Self {
        match result {
            Ok(reply) => Response::Result(reply),
            Err(error) => Response::Error(error),
        }
    }
}

/// Something that happened to a job. A transport forwards these to every
/// caller as they come; each names its job and its project, so a caller
/// keeps the ones it asked for and ignores the rest.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all_fields = "camelCase")]
pub enum Event {
    /// A cutout's masks are being found ahead of an export.
    #[serde(rename = "cutout.progress")]
    CutoutProgress {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// The media being analysed.
        media_id: String,
        /// True while a model downloads, false while it runs.
        fetching: bool,
        /// How far along, `0..=1`.
        fraction: f32,
    },
    /// A stabilized clip's media is being measured ahead of an export.
    #[serde(rename = "stabilize.progress")]
    StabilizeProgress {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// The media being measured.
        media_id: String,
        /// How far along, `0..=1`.
        fraction: f32,
    },
    /// The export moved on.
    #[serde(rename = "export.progress")]
    ExportProgress {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// Frames done.
        frame: i64,
        /// Frames in total.
        total: i64,
        /// "video", "audio" or "mux".
        stage: String,
    },
    /// The export wrote its file. The job is over.
    #[serde(rename = "export.done")]
    ExportDone {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// The file written.
        output: String,
        /// Its picture size.
        width: u32,
        /// Its picture size.
        height: u32,
    },
    /// The export did not write its file. The job is over.
    #[serde(rename = "export.failed")]
    ExportFailed {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// Why: [`ErrorCode::Cancelled`] when asked to stop, otherwise what
        /// went wrong.
        error: ApiError,
    },
    /// A transcription moved on.
    #[serde(rename = "captions.progress")]
    CaptionsProgress {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// "reading" the sound, "loading" the model, or "hearing".
        stage: String,
        /// How far the hearing is, `0..=1`; 0 in the stages before it.
        fraction: f32,
    },
    /// A transcription finished: what was heard, ready for
    /// [`Request::CaptionsPlace`]. The job is over.
    #[serde(rename = "captions.done")]
    CaptionsDone {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// The clip that was heard.
        clip_id: String,
        /// What was heard, in order; empty when nothing was said.
        segments: Vec<CaptionSegment>,
    },
    /// A transcription did not finish. The job is over.
    #[serde(rename = "captions.failed")]
    CaptionsFailed {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// Why: [`ErrorCode::Cancelled`] when asked to stop, otherwise what
        /// went wrong.
        error: ApiError,
    },
    /// A model's download moved on.
    #[serde(rename = "models.progress")]
    ModelsProgress {
        /// The job.
        job: String,
        /// The model.
        id: String,
        /// Bytes received.
        received: u64,
        /// Bytes in all, as the server said or the table estimates.
        total: u64,
        /// True while an archive is unpacked after its bytes are in.
        unpacking: bool,
    },
    /// A model is downloaded and ready. The job is over.
    #[serde(rename = "models.done")]
    ModelsDone {
        /// The job.
        job: String,
        /// The model.
        id: String,
    },
    /// A model did not download. The job is over.
    #[serde(rename = "models.failed")]
    ModelsFailed {
        /// The job.
        job: String,
        /// The model.
        id: String,
        /// Why.
        error: ApiError,
    },
    /// A reading aloud moved on.
    #[serde(rename = "speech.progress")]
    SpeechProgress {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// "loading" the model or "reading".
        stage: String,
        /// How far the reading is, `0..=1`.
        fraction: f32,
    },
    /// The text was read into a file. The job is over.
    #[serde(rename = "speech.done")]
    SpeechDone {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// The sound file written, ready for `media.import`.
        file: String,
        /// Its length in seconds.
        duration: f64,
    },
    /// The reading did not finish. The job is over.
    #[serde(rename = "speech.failed")]
    SpeechFailed {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// Why.
        error: ApiError,
    },
    /// A reverse moved on.
    #[serde(rename = "reverse.progress")]
    ReverseProgress {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// The clip being reversed.
        clip_id: String,
        /// How far the copy is, `0..=1`.
        fraction: f32,
    },
    /// The reversed copy is written. The job is over; pass these fields to
    /// `clips.useReversed` to show it.
    #[serde(rename = "reverse.done")]
    ReverseDone {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// The clip it was asked for.
        clip_id: String,
        /// The copy.
        file: String,
        /// The in-point it was written from.
        source_start: f64,
        /// The seconds of file it covers.
        covered: f64,
    },
    /// The reverse did not finish. The job is over.
    #[serde(rename = "reverse.failed")]
    ReverseFailed {
        /// The job.
        job: String,
        /// The project folder.
        path: String,
        /// Why.
        error: ApiError,
    },
    /// A dubbing job's pipeline moved to a stage.
    #[serde(rename = "dub.progress")]
    DubProgress {
        /// The job.
        job: String,
        /// Empty: dubbing is not tied to a project folder.
        path: String,
        /// The run's working directory.
        workdir: String,
        /// The pipeline stage name.
        stage: String,
        /// How far the stage is, `0..=1`.
        fraction: f32,
    },
    /// The dubbing finished and wrote its summary. The job is over.
    #[serde(rename = "dub.done")]
    DubDone {
        /// The job.
        job: String,
        /// Empty: dubbing is not tied to a project folder.
        path: String,
        /// The run's working directory.
        workdir: String,
        /// The finished media file.
        output: String,
        /// The Chinese subtitle file.
        subtitles_zh: String,
        /// The bilingual subtitle file.
        subtitles_bilingual: String,
        /// The `summary.json` path.
        summary: String,
        /// The extracted or generated title.
        title: String,
    },
    /// The dubbing did not finish. The job is over.
    #[serde(rename = "dub.failed")]
    DubFailed {
        /// The job.
        job: String,
        /// Empty: dubbing is not tied to a project folder.
        path: String,
        /// Why: [`ErrorCode::Cancelled`] when asked to stop, otherwise what
        /// went wrong.
        error: ApiError,
    },
}

impl Event {
    /// [`Event::ExportProgress`] for one report from the renderer.
    pub fn progress(job: &str, path: &str, progress: Progress) -> Event {
        Event::ExportProgress {
            job: job.to_owned(),
            path: path.to_owned(),
            frame: progress.frame,
            total: progress.total,
            stage: progress.stage.to_owned(),
        }
    }

    /// The job this event is about.
    pub fn job(&self) -> &str {
        match self {
            Event::CutoutProgress { job, .. }
            | Event::StabilizeProgress { job, .. }
            | Event::ExportProgress { job, .. }
            | Event::ExportDone { job, .. }
            | Event::ExportFailed { job, .. }
            | Event::CaptionsProgress { job, .. }
            | Event::CaptionsDone { job, .. }
            | Event::CaptionsFailed { job, .. }
            | Event::ModelsProgress { job, .. }
            | Event::ModelsDone { job, .. }
            | Event::ModelsFailed { job, .. }
            | Event::SpeechProgress { job, .. }
            | Event::SpeechDone { job, .. }
            | Event::SpeechFailed { job, .. }
            | Event::ReverseProgress { job, .. }
            | Event::ReverseDone { job, .. }
            | Event::ReverseFailed { job, .. }
            | Event::DubProgress { job, .. }
            | Event::DubDone { job, .. }
            | Event::DubFailed { job, .. } => job,
        }
    }
}

/// What a caller heard in a clip, for [`Request::SpeechCandidates`]: every
/// character with the time it was said at, and the word for how those times
/// were measured.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptInput {
    /// How the times were measured: "fuse" for Fa-zh's per-character times,
    /// "coarse" for the decoder's own token spans. Echoed in the reply's
    /// identity; the analysis reads the times and not this word, so a caller
    /// that says "fuse" and sends coarse times gets an answer as good as the
    /// times it sent.
    pub timing: String,
    /// Where the transcript came from - the command, the clip, the model -
    /// for the reply's identity. Free text, echoed.
    #[serde(default)]
    pub source: String,
    /// Every character in order, spaces left out, each with its start and end.
    pub chars: Vec<TranscriptChar>,
}

/// One character of [`TranscriptInput`].
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptChar {
    /// The character itself: one character, not a word.
    pub ch: String,
    /// Milliseconds from the start of the clip's sound.
    pub start_ms: f64,
    /// Milliseconds from the start of the clip's sound. Equal to `start_ms` for
    /// punctuation, which takes no time of its own.
    pub end_ms: f64,
}

/// What measured a clip's sound, for [`Request::SpeechCandidates`]: a level
/// over time, in dBFS.
///
/// The shape `vedit-audio`'s envelope has - 16 kHz or 48 kHz sound, a 20 ms
/// window and a 10 ms hop - and nothing this call assumes: the rate, the window
/// and the hop are declared here and echoed back, and the analysis measures a
/// breath with the spacing the points actually have.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopeInput {
    /// What measured it - the program, the filter chain, the file - for the
    /// reply's identity. Free text, echoed.
    #[serde(default)]
    pub source: String,
    /// The rate the sound was measured at.
    pub rate_hz: u32,
    /// How much sound one point covers, in milliseconds.
    pub window_ms: f64,
    /// How far the window moves for each point, in milliseconds.
    pub hop_ms: f64,
    /// One level per window, in time order, each at the instant it begins.
    pub points: Vec<EnvelopePoint>,
}

/// One window of [`EnvelopeInput`].
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopePoint {
    /// Milliseconds from the start of the clip's sound: where this window
    /// begins. The clock the transcript's times are on.
    pub at_ms: f64,
    /// The window's level in dBFS: 0 is full scale, and a silent window is a
    /// large negative number rather than a missing one.
    pub db: f64,
}

/// The thresholds [`Request::SpeechCandidates`] runs with, over the defaults
/// where a field is given. A field left out keeps the default, and the reply
/// reports the value that was actually used rather than the one asked for.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitsChange {
    /// The shortest hole between two sentences reported as a silence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_silence_ms: Option<f64>,
    /// The shortest hole between two characters reported as a pause.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_pause_ms: Option<f64>,
    /// The shortest run of quiet frames reported as a breath.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_breath_ms: Option<f64>,
    /// The longest one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_breath_ms: Option<f64>,
    /// The quiet end of the breath band, in dBFS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breath_db_low: Option<f64>,
    /// The loud end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breath_db_high: Option<f64>,
    /// How far into a candidate its suggested in-point is put.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_ms: Option<f64>,
    /// How far back from its end the suggested out-point is put.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_ms: Option<f64>,
}

/// The thresholds that applied, and, when any of them were changed, which.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitsInfo {
    /// The shortest hole between two sentences reported as a silence.
    pub min_silence_ms: f64,
    /// The shortest hole between two characters reported as a pause.
    pub min_pause_ms: f64,
    /// The shortest run reported as a breath.
    pub min_breath_ms: f64,
    /// The longest one.
    pub max_breath_ms: f64,
    /// The quiet end of the breath band, in dBFS.
    pub breath_db_low: f64,
    /// The loud end.
    pub breath_db_high: f64,
    /// How far into a candidate its suggested in-point is put.
    pub lead_ms: f64,
    /// How far back from its end the suggested out-point is put.
    pub tail_ms: f64,
}

/// [`Request::SpeechCandidates`]'s reply: what can be cut, where, and the
/// identity of everything that decided it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidatesReport {
    /// The clip the transcript covers.
    pub clip_id: String,
    /// Every candidate, in clip order.
    pub candidates: Vec<CandidateInfo>,
    /// The thresholds that actually applied: the defaults with the request's
    /// overrides folded in, not the defaults restated.
    pub limits: LimitsInfo,
    /// What decided the answer, named field by field: the file analysed, how
    /// the transcript was timed, what measured the envelope. Two runs whose
    /// identities agree can be compared candidate for candidate.
    pub identity: AnalysisIdentity,
}

/// One place a Chinese read-aloud can be cut.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateInfo {
    /// Which of the three this is.
    pub kind: CandidateKind,
    /// The stretch of the clip it covers, in milliseconds from the start of
    /// the clip's sound - the clock the transcript is on.
    pub source: SpanInfo,
    /// The points to cut for it: inside `source`, inside the sentence it
    /// belongs to, rounded to the millisecond.
    pub suggested: SpanInfo,
    /// Which sentence it belongs to, 0-based, counted the way `sentences` in
    /// the identity counts them. A silence between two sentences belongs to the
    /// one it follows.
    pub sentence: usize,
    /// The mean level of a breath, in dBFS; absent for the two kinds the times
    /// alone decide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_db: Option<f64>,
}

/// What a candidate is for.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CandidateKind {
    /// A hole between two characters of one sentence, long enough to hear and
    /// too short to end a thought.
    Pause,
    /// A stretch with no character in it: the gap between two sentences, or a
    /// long hole inside one.
    Silence,
    /// A breath, heard in the envelope: in a hole between two characters, at a
    /// level between the words and the room.
    Breath,
}

/// From one instant to another, in milliseconds from the start of the clip's
/// sound.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpanInfo {
    /// The earlier instant.
    pub start_ms: f64,
    /// The later one.
    pub end_ms: f64,
}

/// What decided a [`CandidatesReport`].
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisIdentity {
    /// The file analysed, and which of its sound.
    pub source: SourceIdentity,
    /// How the transcript was timed, and how much of it there was.
    pub transcript: TranscriptIdentity,
    /// What measured the sound, when something did. Absent is the reason the
    /// report holds no breath.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<EnvelopeIdentity>,
    /// The `LimitsChange` fields the request set, in the order the reply's
    /// `limits` spells them. Empty when every value is a default.
    pub limits_overridden: Vec<String>,
    /// The sentences the characters and their punctuation make, which is what
    /// `sentence` on a candidate counts and what `source` is checked against:
    /// no candidate covers a stretch of two of them.
    pub sentences: Vec<SentenceInfo>,
}

/// The file a [`CandidatesReport`] is about.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceIdentity {
    /// The clip the sound was taken from.
    pub clip_id: String,
    /// The file itself.
    pub path: String,
    /// Its size in bytes.
    pub size_bytes: u64,
    /// Its SHA-256, when the request asked for one (`digest`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Which sound stream of it the clip shows, when the clip names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_stream: Option<u32>,
    /// Where in the file the clip starts, in seconds: the transcript's zero is
    /// this instant of the sound.
    pub source_start: f64,
}

/// How the times handed to a report were measured.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptIdentity {
    /// "fuse" or "coarse", as the request declared it.
    pub timing: String,
    /// Where the request said the transcript came from.
    pub source: String,
    /// How many characters were analysed.
    pub chars: usize,
    /// How many sentences they and their punctuation make.
    pub sentences: usize,
    /// The first character's start, and the last one's end, in milliseconds.
    pub first_ms: f64,
    /// The last character's end.
    pub last_ms: f64,
}

/// What measured the sound a [`CandidatesReport`] was made from.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopeIdentity {
    /// Where the request said the envelope came from.
    pub source: String,
    /// The rate the request declared it was measured at.
    pub rate_hz: u32,
    /// How much sound one point covers.
    pub window_ms: f64,
    /// How far apart the points are.
    pub hop_ms: f64,
    /// How many points were analysed, and how far they reach, in milliseconds.
    pub points: usize,
    /// The first point's instant.
    pub first_ms: f64,
    /// The last one's.
    pub last_ms: f64,
}

/// One sentence of the transcript, as the reply's identity lists it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SentenceInfo {
    /// Which sentence, from zero.
    pub index: usize,
    /// Its first character's start.
    pub start_ms: f64,
    /// Its last character's end.
    pub end_ms: f64,
}

// ----- the editorial cut ---------------------------------------------------

/// What to take out, for [`Request::EditorialCut`]: one of the three ways the
/// review tools say it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EditorialSelect {
    /// The characters `[from, to)`, counted the way the transcript's `chars`
    /// counts them, spaces left out. The cut runs from the first one's start to
    /// the last one's end.
    Chars {
        /// The first character to delete.
        from: usize,
        /// One past the last.
        to: usize,
    },
    /// The candidates with these indices, as `speech.candidates` gave them for
    /// the same transcript (and the same envelope, when one is sent): each cut
    /// runs over that candidate's `suggested` span.
    Candidates {
        /// Which candidates, in any order; a repeat counts once.
        indices: Vec<usize>,
    },
    /// Everything but these characters: the gaps between the ranges, and
    /// everything before the first and after the last, are what the cut takes.
    Keep {
        /// The ranges to keep, `[from, to)` each, in any order.
        ranges: Vec<CharacterRange>,
    },
}

/// A run of a transcript's characters, for [`EditorialSelect::Keep`].
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterRange {
    /// The first character kept.
    pub from: usize,
    /// One past the last.
    pub to: usize,
}

/// [`Request::EditorialCut`]'s reply: the cut as one batch of commands, and
/// everything a person and a program can check it against.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialPlan {
    /// The whole cut as one command: hand it to `edit.apply` as its `command`
    /// and it lands as one transaction, one step of undo, undone by one undo.
    /// Its `commands` are the batch, in the order they must run.
    pub batch: Command,
    /// Every stretch of the timeline taken out, in time order.
    pub cuts: Vec<EditorialCut>,
    /// What each lane the cut named lost.
    pub lanes: Vec<EditorialLane>,
    /// Every caption cue the cut changed, in time order.
    pub captions: Vec<EditorialCaption>,
    /// Where the sequence ended before the cut and after it.
    pub duration: EditorialDuration,
    /// One line per cut: where it is, how long, and what was said there.
    pub summary: Vec<String>,
    /// One line per command in the batch, in the same order, saying why it is
    /// there.
    pub notes: Vec<String>,
    /// What the plan was made from.
    pub identity: EditorialIdentity,
}

/// One stretch of the timeline taken out.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialCut {
    /// Where it starts, in seconds on the timeline.
    pub start: f64,
    /// Where it ends.
    pub end: f64,
    /// How long it is, in seconds.
    pub len: f64,
    /// The characters of the transcript it takes out.
    pub text: String,
}

/// What a cut did to one lane.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialLane {
    /// The lane.
    pub track_id: String,
    /// What it was to the cut: `picture`, `voice` or `caption`.
    pub role: String,
    /// The clips taken out whole.
    pub removed: Vec<String>,
    /// The clip trimmed back to where the cut begins, if one was in the way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trimmed: Option<String>,
}

/// What a cut did to one caption cue.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialCaption {
    /// The cue.
    pub clip_id: String,
    /// What it said before, and what it says now: empty when it went.
    pub was: String,
    /// The words it has left.
    pub now: String,
    /// How many characters were taken out of it.
    pub removed_chars: usize,
    /// Where it is now, in seconds, and how long.
    pub start: f64,
    /// How long it is now, in seconds.
    pub len: f64,
    /// Whether the cut left nothing of it, so it went.
    pub gone: bool,
}

/// Where a sequence ended before a cut, and after it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialDuration {
    /// The end of the longest lane before the cut, in seconds.
    pub before: f64,
    /// The same after it.
    pub after: f64,
    /// How much of the timeline the cuts take out: the sum of their lengths,
    /// which is what `before - after` comes to when a cut is inside the lanes
    /// it names.
    pub removed: f64,
}

/// What a plan was made from.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialIdentity {
    /// The clip the transcript was made from.
    pub clip_id: String,
    /// The timeline it was planned on.
    pub sequence_id: String,
    /// Whether that timeline's linkage was on: a cut refuses one that is, so
    /// this is always false.
    pub linkage: bool,
    /// Every lane the plan read, and what it read it as.
    pub lanes: Vec<EditorialLaneRole>,
    /// The transcript it was planned against.
    pub transcript: TranscriptIdentity,
    /// The timeline itself, lane by lane and clip by clip, as
    /// `track:clip@start+len` in seconds. Two plans made against the same string
    /// were made against the same timeline; any edit that moves a clip changes
    /// it.
    pub snapshot: String,
}

/// One lane of the timeline a plan was made on, and the role the cut read it as.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorialLaneRole {
    /// The lane.
    pub track_id: String,
    /// What it was to the cut: `picture`, `voice`, `caption` or `other`.
    pub role: String,
}

// ----- the read-through and the word list ----------------------------------

/// The six thresholds a comparison is judged by, for
/// [`Request::ScriptCompare`], over the defaults where a field is given: a
/// field left out keeps the default, and the reply reports the value that
/// actually applied rather than the one asked for.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptLimitsChange {
    /// How far the script and the voice may fall out of step, on both sides at
    /// once, and still be the same words read slightly off; 1 when absent. At 2
    /// a different word said in the place of another is absorbed as a misread
    /// character, and a real skip and a real addition disappear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_gap_chars: Option<usize>,
    /// How long a repeat must be, in characters, to be a clause begun again
    /// rather than a word said twice by accident; 3 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_min_chars: Option<usize>,
    /// The longest silence between two attempts at the same half, in
    /// milliseconds; 800 when absent. The same words after a longer pause are
    /// two mentions, not a restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_max_gap_ms: Option<f64>,
    /// The shortest phrase, in characters, a repeat of which counts as a
    /// deliberate repetition rather than a stutter; 3 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_min_chars: Option<usize>,
    /// How far apart in the script two copies of a phrase may be, in script
    /// characters, and still be one deliberate repetition; 40 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat_window_chars: Option<usize>,
    /// The largest alignment table a comparison will build, in cells; 25 000 000
    /// when absent. Two thousand characters against two thousand is four
    /// million cells and runs in milliseconds; twenty thousand against twenty
    /// thousand is four hundred million and is refused rather than run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cells: Option<usize>,
}

/// The thresholds that applied to a comparison.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptLimitsInfo {
    /// How far the two texts may fall out of step and still be the same words.
    pub merge_gap_chars: usize,
    /// How long a repeat must be to be a clause begun again.
    pub restart_min_chars: usize,
    /// The longest silence between two attempts at the same half.
    pub restart_max_gap_ms: f64,
    /// The shortest phrase a deliberate repetition has.
    pub repeat_min_chars: usize,
    /// How far apart in the script two copies of a deliberate phrase may be.
    pub repeat_window_chars: usize,
    /// The largest alignment table it was allowed to build.
    pub max_cells: usize,
}

/// What a stretch of the read-through is, for [`ScriptItem::kind`].
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScriptItemKind {
    /// 对上了: the script has these words and the voice said them. Not a finding.
    Matched,
    /// 漏说: the script has these words and the voice does not.
    Missing,
    /// 多说: the voice has these words and the script does not - a slip, a
    /// filler, a sentence read off the cuff.
    Extra,
    /// 半句重来: half a clause said, abandoned, and begun again.
    Restarted,
    /// 稿中有意重复: the script says the same words twice on purpose - a parallel
    /// clause - and the voice said them twice too. Never a [`ScriptItemKind::Extra`].
    #[serde(rename = "repeated")]
    RepeatedInScript,
}

/// A stretch that did match, which a finding beside it points at: the two
/// spans and when they were heard.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptAnchor {
    /// The stretch in the script, counting its characters with the whitespace
    /// left out.
    pub script: CharacterRange,
    /// The same stretch in the transcript's `chars`.
    pub heard: CharacterRange,
    /// When it was heard: from the first character's start to the last one's
    /// end, in milliseconds from the start of the clip's sound.
    pub time: SpanInfo,
}

/// One stretch of the read-through, in reading order.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptItem {
    /// What it is.
    pub kind: ScriptItemKind,
    /// Where it is in the script; absent for an `extra`, which the script does
    /// not have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<CharacterRange>,
    /// Where it is in the transcript; absent for a `missing`, which was never
    /// heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard: Option<CharacterRange>,
    /// When it was heard, in milliseconds; absent for a `missing`, and never
    /// invented for one - words nobody said have no time, and a cut built on a
    /// guess would land in the wrong place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<SpanInfo>,
    /// The script it covers, quoted as the script has it; absent for an
    /// `extra`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_text: Option<String>,
    /// The words it covers, quoted as the transcript has them; absent for a
    /// `missing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard_text: Option<String>,
    /// The last stretch before it that did match, when there is one: where a
    /// person puts the playhead to listen to what went wrong here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near_before: Option<ScriptAnchor>,
    /// The first stretch after it that did match, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub near_after: Option<ScriptAnchor>,
    /// Every place it was heard more than once: for `restarted`, every attempt,
    /// the one in `heard` last; for `repeated`, one span per copy of the phrase,
    /// the first copy first. Empty for every other kind.
    #[serde(default)]
    pub again: Vec<CharacterRange>,
}

/// What a comparison found, in the terms a person reads it in: the counts a
/// program reads first, then one line per finding, then one line per note about
/// the comparison itself.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptSummary {
    /// How many stretches were read as written.
    pub matched: usize,
    /// How many characters those stretches cover in the script.
    pub matched_chars: usize,
    /// How many stretches the voice skipped.
    pub missing: usize,
    /// How many stretches were said without the script.
    pub extra: usize,
    /// How many attempts at a half were a second go at it.
    pub restarted: usize,
    /// How many phrases the script repeats on purpose.
    pub repeated: usize,
    /// One line per finding, in reading order.
    pub lines: Vec<String>,
    /// One line per note about the comparison: what was compared, what was not,
    /// and the thresholds it was judged by.
    pub notes: Vec<String>,
}

/// What a [`ScriptReport`] was made from.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptIdentity {
    /// The clip the transcript was made from.
    pub clip_id: String,
    /// The transcript it was compared against.
    pub transcript: TranscriptIdentity,
    /// How many characters the script has, its whitespace left out: the spans in
    /// the items count these.
    pub script_chars: usize,
    /// The `ScriptLimitsChange` fields the request set, in the order the reply's
    /// `limits` spells them. Empty when every value is a default.
    pub limits_overridden: Vec<String>,
    /// The timeline the comparison was anchored on, lane by lane and clip by
    /// clip, as `track:role[clip@start+len]`. Two reports made against the same
    /// string were made against the same clips in the same places.
    pub snapshot: String,
}

/// [`Request::ScriptCompare`]'s reply: the read-through, stretch by stretch,
/// with the summary that counts it and the identity of what it was made from.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptReport {
    /// Every stretch, in the order of the reading.
    pub items: Vec<ScriptItem>,
    /// The same, in a person's terms.
    pub summary: ScriptSummary,
    /// The thresholds the comparison was judged by.
    pub limits: ScriptLimitsInfo,
    /// What it was made from.
    pub identity: ScriptIdentity,
}

/// The cue a suggestion sits in, and which of its characters.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VocabularyCue {
    /// The caption cue: a text clip on a caption lane.
    pub clip_id: String,
    /// Which of its characters, counting from zero, whitespace included.
    pub from: usize,
    /// One past the last of them.
    pub to: usize,
}

/// One place the word list thinks the transcript is wrong: everything a person
/// needs in order to decide, and nothing that has happened.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VocabularySuggestion {
    /// Which term of the list this is, counting from zero.
    pub term: usize,
    /// The characters of the transcript's `chars` that were heard wrongly.
    pub heard: CharacterRange,
    /// When they were said, in milliseconds from the start of the clip's sound.
    pub time: SpanInfo,
    /// What the transcript says there now.
    pub was: String,
    /// What the list would write instead.
    pub now: String,
    /// The cue that says them, when the request asked for the cues and one does;
    /// absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cue: Option<VocabularyCue>,
    /// How sure the list is, from zero to one: 0.95 for the same glyphs wide and
    /// narrow, 0.90 for the same letters in another case, 0.85 for two
    /// characters or more, 0.60 for a replacement that changes the length of the
    /// words, and 0.35 for one character.
    pub confidence: f64,
    /// Whether this build would tick its box: unmarked, and at or above the
    /// crate's own line. A marked suggestion is never preselected.
    pub preselected: bool,
    /// Why this one is for a person and not for a batch; absent is the ordinary
    /// case. Never applied by a batch while it is marked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<String>,
    /// One line, for a person: what is wrong and why the list thinks so.
    pub why: String,
}

/// What a [`VocabularySuggestions`] was made from.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VocabularyIdentity {
    /// The clip the transcript was made from.
    pub clip_id: String,
    /// The transcript the list was held against.
    pub transcript: TranscriptIdentity,
    /// How many terms the list holds; a suggestion's `term` counts these.
    pub terms: usize,
    /// Whether the request asked for the suggestions to be placed in the
    /// timeline's cues.
    pub snapshot: bool,
    /// The timeline the suggestions were placed against, lane by lane and clip by
    /// clip, in the same form `script.compare` gives it.
    pub timeline: String,
}

/// [`Request::VocabSuggest`]'s reply: what the list would rewrite, where, and
/// which of them a caller may tick for it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VocabularySuggestions {
    /// One per place the list thinks is wrong, in the order of the words.
    pub suggestions: Vec<VocabularySuggestion>,
    /// The indices of the suggestions this build would tick, which is what a
    /// caller that wants the ordinary case selects.
    pub preselected: Vec<usize>,
    /// What it was made from.
    pub identity: VocabularyIdentity,
}

/// A note a caller is adding: where on the timeline it was written, what is
/// wrong there, and - when there is one - the frame and the file it is about.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewNoteDraft {
    /// Where on the timeline the note was written, in seconds from the start.
    /// A negative one is refused.
    pub at: f64,
    /// What is wrong, in the person's words. Blank is refused: a note with
    /// nothing wrong in it is not one.
    pub problem: String,
    /// A picture of the frame, named from the project's own folder - never an
    /// absolute path, which would tie the project to the machine that wrote it.
    #[serde(default)]
    pub screenshot: Option<String>,
    /// The file the note is about, when it is about one.
    #[serde(default)]
    pub media: Option<ReviewMediaInput>,
}

/// What a caller changes about a note it already has. Every field left out is
/// left as it was.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewNotePatch {
    /// Where on the timeline, in seconds: the note moves.
    #[serde(default)]
    pub at: Option<f64>,
    /// What is wrong.
    #[serde(default)]
    pub problem: Option<String>,
    /// A new screenshot, named from the project's folder; an empty string takes
    /// the screenshot off. A note with a screenshot that is no longer there is
    /// not this call's business - the file is the person's.
    #[serde(default)]
    pub screenshot: Option<String>,
    /// `open` or `done`; the same as `op: "done"` and `op: "reopen"`, said as
    /// a field.
    #[serde(default)]
    pub status: Option<String>,
}

/// The file a note is about, as a caller names it: the bin's id for it, and
/// where it is.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewMediaInput {
    /// The media's id in the project's bin. One the bin does not hold is
    /// refused: a note about a file that was never there is not a review note.
    pub id: String,
    /// The path to record; the bin's own when absent. A path inside the
    /// project's folder is recorded from that folder, so the note stays right
    /// when the project is moved.
    #[serde(default)]
    pub path: Option<String>,
}

/// One note as `review.notes` hands it back.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewNoteInfo {
    /// `n1`, `n2`, …: minted when the note was made, and never handed out
    /// twice, deleted notes included.
    pub id: String,
    /// Where on the timeline, in seconds from the start.
    pub at: f64,
    /// What is wrong.
    pub problem: String,
    /// The screenshot, named from the project's folder.
    pub screenshot: Option<String>,
    /// The file the note is about, when it is about one.
    pub media: Option<ReviewMediaInfo>,
    /// `open` or `done`.
    pub status: String,
    /// When the note was made, `YYYY-MM-DDTHH:MM:SSZ` in UTC.
    pub created: String,
    /// When it was last changed, in the same form.
    pub updated: String,
}

/// The file a note points at, as the note recorded it.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewMediaInfo {
    /// The media's id in the bin, as the note recorded it.
    pub id: String,
    /// The path the note recorded: from the project's folder when the file is
    /// inside it, as the bin held it otherwise.
    pub path: String,
}

/// A note pointing at material that is not there any more.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewMissingInfo {
    /// The note that points at it.
    pub id: String,
    /// The media it points at.
    pub media: String,
    /// The path the note recorded.
    pub path: String,
    /// Where the bin holds that media now, when that is somewhere else.
    pub now: Option<String>,
    /// What went: `notInBin` when the project's media bin has lost the media,
    /// `fileGone` when the file the note recorded is not there any more.
    pub why: String,
    /// The same, as one line: which note, which media, and what is wrong.
    pub message: String,
}

/// What `review.notes` answers: every note as it stands, the one that changed,
/// and the notes whose material has gone.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewReport {
    /// The notes, sorted by `at`.
    pub notes: Vec<ReviewNoteInfo>,
    /// The note this call changed, when it changed one.
    pub changed_id: Option<String>,
    /// The notes that point at material which is not there any more: the bin
    /// has lost the media, or the file it recorded is gone.
    pub missing: Vec<ReviewMissingInfo>,
    /// One line for a person: what happened, how many notes there are, and
    /// every note whose material has gone.
    pub message: String,
}

/// The plan's commands as the API spells them, for the reply's batch.
///
/// A plan is made of the document's own commands, and a caller makes it with
/// `edit.apply`, so what a reply hands back has to be what `edit.apply` reads:
/// this is the one place the two spellings meet. `None` for a command a cut does
/// not make; a test holds every plan's batch to five kinds, all of them here.
pub fn wire_command(command: &doc::Command) -> Option<Command> {
    Some(match command {
        doc::Command::Batch { commands } => Command::Batch {
            commands: commands
                .iter()
                .map(wire_command)
                .collect::<Option<Vec<Command>>>()?,
        },
        doc::Command::SplitClips { items, at } => Command::SplitClips {
            clip_ids: items.iter().map(ToString::to_string).collect(),
            time: at.display_seconds(),
        },
        doc::Command::RemoveClips { items, ripple } => Command::RemoveClips {
            clip_ids: items.iter().map(ToString::to_string).collect(),
            ripple: *ripple,
        },
        doc::Command::TrimClip {
            item,
            edge,
            delta,
            ripple,
        } => Command::TrimClip {
            clip_id: item.to_string(),
            edge: match edge {
                doc::Edge::Head => crate::wire::TrimEdge::Start,
                doc::Edge::Tail => crate::wire::TrimEdge::End,
            },
            delta: delta.display_seconds(),
            ripple: *ripple,
        },
        doc::Command::MoveClips { moves } => Command::MoveClips {
            moves: moves
                .iter()
                .map(|step| crate::wire::ClipMove {
                    clip_id: step.item.to_string(),
                    start: step.start.display_seconds(),
                    track_id: step.lane.map(|lane| lane.to_string()),
                })
                .collect(),
        },
        doc::Command::UpdateClip { item, patch } => Command::UpdateClip {
            clip_id: item.to_string(),
            patch: crate::wire::ClipPatch {
                text: patch.title.as_ref().map(|title| Some(TextStyle::of(title))),
                ..crate::wire::ClipPatch::default()
            },
        },
        _ => return None,
    })
}
