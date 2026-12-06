// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The review notes: what a person watching the picture says is wrong with it,
//! kept in a file of its own in the project's folder.
//!
//! Reviewing a cut is not editing it. Somebody watches the picture and writes
//! down "at 1:23 the logo covers the face" or "the word at 4:07 is wrong" -
//! and the note has to survive closing the project, moving the folder and
//! coming back a week later, without the document knowing anything about it.
//! That is why this is a **sidecar**: [`FILE`] sits beside `project.concat` in
//! the project's folder, and `project.save` does not carry it, `project.concat`
//! does not mention it, and undoing an edit does not touch it. A feedback note
//! is not an edit; a note that was an edit would have to be undone, and nobody
//! undoes a note.
//!
//! # What a note is
//!
//! | the field | what it says |
//! |---|---|
//! | `id` | `n1`, `n2`, … - minted here when the note is made, never minted twice |
//! | `at` | where on the timeline the person was looking, in seconds |
//! | `problem` | what is wrong, in the person's words - a blank one is refused, because a note with nothing wrong with it is not one |
//! | `screenshot` | optionally, a picture of the frame: a path **from the project's folder**, never an absolute one |
//! | `media` | optionally, the file the note is about: the bin's id for it **and** the path recorded when the note was written |
//! | `status` | `open` or `done` |
//! | `created`, `updated` | when the note was made, and when it was last changed |
//!
//! The file itself is one JSON object carrying its own version, so a build
//! that does not know a format says so instead of reading it wrongly:
//!
//! ```json
//! {
//!   "concat-review": 1,
//!   "next": 4,
//!   "notes": [
//!     {
//!       "id": "n1",
//!       "at": 12.5,
//!       "problem": "字挡住了脸",
//!       "screenshot": "review/n1.png",
//!       "media": { "id": "m1", "path": "media/talk.mp4" },
//!       "status": "open",
//!       "created": "2026-12-06T10:00:00Z",
//!       "updated": "2026-12-06T10:00:00Z"
//!     }
//!   ]
//! }
//! ```
//!
//! `next` is the number the next id is minted from, and it is written into the
//! file for one reason: a note that is deleted must not have its id handed to
//! the next one. `n3` was a note somebody talked about; `n3` is never a
//! different note. Parsing a file whose `next` is behind its notes raises it
//! rather than refusing the file, so the promise holds for a file edited by
//! hand as well.
//!
//! # The times
//!
//! A [`Stamp`] is UTC to the second, `2026-12-06T10:00:00Z`. Nothing here
//! reads a clock: the caller says when the change happened, and
//! [`Stamp::unix`] is the arithmetic that turns a Unix time - what every
//! standard library hands out - into that text. A stamp is validated as a shape
//! and as ranges, and never parsed into a machine time, so no time zone is
//! involved and the same text reads the same everywhere.
//!
//! # The material a note points at
//!
//! A note may be about a file in the bin. The bin can lose that file: the
//! person takes the media out, the file is deleted from disk, the folder is
//! copied without it. [`Review::missing`] is the answer to "which notes point
//! at material that is not there any more", and it names the note and the
//! media rather than counting them - a list of broken notes nobody can act on
//! is worse than no list. It takes the bin's own table and a callback for "is
//! this path still there", because **this crate does not touch the disk**:
//! whether a file exists is the caller's question, asked with the caller's own
//! idea of where the project's folder is.
//!
//! # Nothing refuses quietly
//!
//! Every [`Fail`] names the note and the field: `note n2's \`at\` is "12", and
//! it has to be a number of seconds…`, `note n3's \`problem\` is empty…`,
//! `the review file is version 2, and this build reads version 1`. A note can
//! be added, changed, marked done, reopened and removed, and each of those
//! says which note it did not find if the id is not one of the file's.
//!
//! ```no_run
//! use vedit_editorial::review::{Draft, Review, Stamp};
//!
//! let mut review = Review::new();
//! let id = review
//!     .add(
//!         Draft {
//!             at: 12.5,
//!             problem: "字挡住了脸".to_owned(),
//!             ..Draft::default()
//!         },
//!         Stamp::unix(1_800_000_000),
//!     )
//!     .expect("a note with a problem in it");
//! assert_eq!(id, "n1");
//! // The text is the file, and reading it gives the notes back.
//! let text = review.to_text();
//! assert_eq!(Review::parse(&text).expect("what was just written"), review);
//! ```

use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// The file a project's review notes live in, named from the project's folder.
///
/// One file, beside the document and never part of it: `project.concat` is the
/// edit and this is the feedback, which is why a save does not write it and an
/// undo does not touch it.
pub const FILE: &str = "review.json";

/// The key the format's version is written under: a reader that does not know
/// it refuses the file by name instead of guessing.
const KEY: &str = "concat-review";

/// The format this build writes and reads.
pub const VERSION: u64 = 1;

/// A project's review notes, and the number the next id is minted from.
#[derive(Clone, PartialEq, Debug)]
pub struct Review {
    /// The notes, in the order they were added.
    notes: Vec<Note>,
    /// The number the next note's id is minted from: one past every id this
    /// file has ever minted, deleted ones included.
    next: u64,
}

impl Default for Review {
    fn default() -> Review {
        Review::new()
    }
}

impl Review {
    /// A project with no notes yet.
    pub fn new() -> Review {
        Review {
            notes: Vec::new(),
            next: 1,
        }
    }

    /// What a project's review file says.
    ///
    /// An empty text is refused: a file that says nothing is a file something
    /// went wrong with, and reading it as "no notes" would lose them silently
    /// when the next change writes it back.
    pub fn parse(text: &str) -> Result<Review, Fail> {
        let root: Value = serde_json::from_str(text).map_err(|error| Fail::BadJson {
            why: error.to_string(),
        })?;
        let Some(fields) = root.as_object() else {
            return Err(Fail::BadShape {
                found: kind_of(&root),
            });
        };
        let Some(version) = fields.get(KEY) else {
            return Err(Fail::NoVersion);
        };
        let Some(version) = version.as_u64() else {
            return Err(Fail::BadVersion {
                found: version.to_string(),
            });
        };
        if version != VERSION {
            return Err(Fail::Version {
                found: version,
                known: VERSION,
            });
        }
        let declared = match fields.get("next") {
            None | Some(Value::Null) => 0,
            Some(value) => value.as_u64().ok_or_else(|| Fail::BadNext {
                found: value.to_string(),
            })?,
        };
        let empty = Vec::new();
        let listed = match fields.get("notes") {
            None | Some(Value::Null) => &empty,
            Some(Value::Array(notes)) => notes,
            Some(other) => {
                return Err(Fail::BadNotes {
                    found: kind_of(other),
                });
            }
        };
        let mut notes: Vec<Note> = Vec::with_capacity(listed.len());
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for (index, value) in listed.iter().enumerate() {
            let note = note_of(value, index)?;
            if let Some(first) = seen.get(&note.id) {
                return Err(Fail::DuplicateId {
                    id: note.id,
                    first: *first,
                    at: index + 1,
                });
            }
            seen.insert(note.id.clone(), index + 1);
            notes.push(note);
        }
        // No id is ever handed out twice, whatever the file's `next` says.
        let highest = notes
            .iter()
            .map(|note| id_number(&note.id))
            .max()
            .unwrap_or(0);
        Ok(Review {
            notes,
            next: declared.max(highest + 1).max(1),
        })
    }

    /// The file's text, ready to be written into the project's folder.
    ///
    /// The same notes always write the same bytes: every field is written,
    /// absent ones as `null`, and the keys come out in one order. A file is
    /// therefore stable across a round trip, and a review that changed the
    /// notes and nothing else shows exactly that in a diff.
    pub fn to_text(&self) -> String {
        let mut root = Map::new();
        root.insert(KEY.to_owned(), Value::from(VERSION));
        root.insert("next".to_owned(), Value::from(self.next));
        root.insert(
            "notes".to_owned(),
            Value::Array(self.notes.iter().map(note_json).collect()),
        );
        serde_json::to_string_pretty(&Value::Object(root))
            .expect("a value of strings and numbers always writes")
    }

    /// The notes, in the order they were added.
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    /// The notes as a reply shows them: by `at`, and by the order they were
    /// minted where two are at the same instant.
    pub fn sorted(&self) -> Vec<&Note> {
        let mut sorted: Vec<&Note> = self.notes.iter().collect();
        sorted.sort_by(|one, other| {
            one.at
                .total_cmp(&other.at)
                .then_with(|| id_number(one.id.as_str()).cmp(&id_number(other.id.as_str())))
        });
        sorted
    }

    /// One note by its id.
    pub fn get(&self, id: &str) -> Option<&Note> {
        self.notes.iter().find(|note| note.id == id)
    }

    /// How many notes the project has.
    pub fn len(&self) -> usize {
        self.notes.len()
    }

    /// Whether it has none, which is a project nobody has reviewed yet.
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// Adds the note `draft` describes, stamped `stamp`, and says its id.
    ///
    /// The id is minted from the file's own counter, so a note that was
    /// deleted never gives its id to another one. Nothing is minted when the
    /// draft is refused, so a refusal leaves the counter where it was.
    pub fn add(&mut self, draft: Draft, stamp: Stamp) -> Result<String, Fail> {
        let id = format!("n{}", self.next);
        let name = format!("note {id}");
        check_at(&name, draft.at)?;
        check_problem(&name, &draft.problem)?;
        if let Some(screenshot) = &draft.screenshot {
            check_screenshot(&name, screenshot)?;
        }
        if let Some(media) = &draft.media {
            check_media(&name, media)?;
        }
        self.notes.push(Note {
            id: id.clone(),
            at: draft.at,
            problem: draft.problem.trim().to_owned(),
            screenshot: draft.screenshot,
            media: draft.media,
            status: Status::Open,
            created: stamp.clone(),
            updated: stamp,
        });
        self.next += 1;
        Ok(id)
    }

    /// Changes the note `id` to what `patch` says, and hands it back as it now
    /// stands.
    ///
    /// A field the patch leaves out is left alone, and the note's `updated` is
    /// stamped whatever changed, so a reader can tell a note nobody touched
    /// from one somebody looked at. Nothing changes when a field is refused.
    pub fn update(&mut self, id: &str, patch: Patch, stamp: Stamp) -> Result<Note, Fail> {
        let name = format!("note {id}");
        // Checked before anything is written, so a refusal changes nothing.
        if let Some(at) = patch.at {
            check_at(&name, at)?;
        }
        if let Some(problem) = &patch.problem {
            check_problem(&name, problem)?;
        }
        if let Some(Some(screenshot)) = &patch.screenshot {
            check_screenshot(&name, screenshot)?;
        }
        let index = self.find(id)?;
        let note = &mut self.notes[index];
        if let Some(at) = patch.at {
            note.at = at;
        }
        if let Some(problem) = patch.problem {
            note.problem = problem.trim().to_owned();
        }
        if let Some(screenshot) = patch.screenshot {
            note.screenshot = screenshot;
        }
        if let Some(status) = patch.status {
            note.status = status;
        }
        note.updated = stamp;
        Ok(note.clone())
    }

    /// Marks the note `id` open or done.
    ///
    /// Marking a note the way it already is is doing it once: the status is
    /// set and the note comes back, and its `updated` only moves when the
    /// status did.
    pub fn set_status(&mut self, id: &str, status: Status, stamp: Stamp) -> Result<Note, Fail> {
        let index = self.find(id)?;
        let note = &mut self.notes[index];
        if note.status != status {
            note.status = status;
            note.updated = stamp;
        }
        Ok(note.clone())
    }

    /// Takes the note `id` out of the file and hands it back.
    ///
    /// Its id is not minted again: the counter in the file only ever climbs.
    pub fn remove(&mut self, id: &str) -> Result<Note, Fail> {
        let index = self.find(id)?;
        Ok(self.notes.remove(index))
    }

    /// Which notes point at material that is not there any more.
    ///
    /// `bin` is the project's own media table, as id and path: a note whose
    /// media the bin does not hold is [`Why::NotInBin`], and a note whose
    /// recorded path `there` says is gone is [`Why::FileGone`]. A note with no
    /// media is never missing anything, and a note is reported once.
    ///
    /// The paths are handed to `there` exactly as they were recorded, because
    /// resolving one against the project's folder is the caller's business -
    /// this crate knows no folders.
    pub fn missing(
        &self,
        bin: &BTreeMap<String, String>,
        there: impl Fn(&str) -> bool,
    ) -> Vec<Missing> {
        let mut missing = Vec::new();
        for note in &self.notes {
            let Some(media) = &note.media else {
                continue;
            };
            match bin.get(&media.id) {
                None => missing.push(Missing {
                    note: note.id.clone(),
                    media: media.clone(),
                    why: Why::NotInBin,
                    now: None,
                }),
                Some(now) => {
                    if !there(&media.path) {
                        missing.push(Missing {
                            note: note.id.clone(),
                            media: media.clone(),
                            why: Why::FileGone,
                            now: (now != &media.path).then(|| now.clone()),
                        });
                    }
                }
            }
        }
        missing
    }

    /// Where the note `id` is in the file, or the refusal that names the ids
    /// there are.
    fn find(&self, id: &str) -> Result<usize, Fail> {
        self.notes
            .iter()
            .position(|note| note.id == id)
            .ok_or_else(|| Fail::NoSuchNote {
                id: id.to_owned(),
                notes: self.notes.len(),
            })
    }
}

/// One review note: where on the timeline the person was looking, what was
/// wrong there, and whether it has been dealt with.
#[derive(Clone, PartialEq, Debug)]
pub struct Note {
    /// `n1`, `n2`, …: minted when the note is made, and never reused.
    pub id: String,
    /// Where on the timeline the person was looking, in seconds.
    pub at: f64,
    /// What is wrong, in the person's words. Never blank.
    pub problem: String,
    /// A picture of the frame, named from the project's folder.
    pub screenshot: Option<String>,
    /// The file the note is about, when it is about one.
    pub media: Option<Media>,
    /// Whether the note has been dealt with.
    pub status: Status,
    /// When the note was made.
    pub created: Stamp,
    /// When it was last changed.
    pub updated: Stamp,
}

/// The file a note points at: the bin's id for it, and where it was when the
/// note was written.
///
/// Both are kept because they answer different questions. The id is what the
/// bin knows the file by, so "the media is still in the project" is asked of
/// the id; the recorded path is where a person would have looked, and that is
/// what "the file is gone" is asked of. A note whose id the bin has lost is a
/// note about a file somebody took out of the project; a note whose recorded
/// path is gone is one about a file that was deleted or moved.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Media {
    /// The bin's id for the file.
    pub id: String,
    /// Where the file was when the note was written.
    pub path: String,
}

/// Whether a note has been dealt with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    /// Somebody wrote it down and nobody has dealt with it.
    Open,
    /// It has been dealt with, and stays in the file to say so.
    Done,
}

impl Status {
    /// The word the file, the API and a person all use for it.
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Open => "open",
            Status::Done => "done",
        }
    }

    /// The status a word names, or `None` for a word that is not one.
    pub fn parse(word: &str) -> Option<Status> {
        match word {
            "open" => Some(Status::Open),
            "done" => Some(Status::Done),
            _ => None,
        }
    }
}

/// When a note was made or last changed: UTC, to the second.
///
/// A stamp is text and stays text: it is written, read back and compared, and
/// never turned into a machine time, so no time zone and no calendar library
/// can make the same file read differently on two machines.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Stamp(String);

impl Stamp {
    /// The instant `seconds` after 1970 began, as UTC, to the second.
    ///
    /// The caller says when; this only writes it down. A time before 1970 is
    /// written as the date it was, rather than refused - a clock can be wrong
    /// and a note made at a wrong time is still a note.
    pub fn unix(seconds: i64) -> Stamp {
        let days = seconds.div_euclid(86_400);
        let rest = seconds.rem_euclid(86_400);
        let (year, month, day) = civil(days);
        Stamp(format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
            rest / 3_600,
            rest % 3_600 / 60,
            rest % 60
        ))
    }

    /// The instant a stamp's text names, or why the text is not one.
    ///
    /// The shape is checked - `YYYY-MM-DDTHH:MM:SSZ` - with the ranges of the
    /// numbers in it, and the calendar is not: a 31st of February is a file
    /// somebody typed, not a time this crate has to have an opinion about.
    pub fn parse(text: &str) -> Result<Stamp, &'static str> {
        let bytes = text.as_bytes();
        let shape = bytes.len() == 20
            && bytes[4] == b'-'
            && bytes[7] == b'-'
            && bytes[10] == b'T'
            && bytes[13] == b':'
            && bytes[16] == b':'
            && bytes[19] == b'Z'
            && bytes
                .iter()
                .enumerate()
                .all(|(at, byte)| matches!(at, 4 | 7 | 10 | 13 | 16 | 19) || byte.is_ascii_digit());
        if !shape {
            return Err("it is not `YYYY-MM-DDTHH:MM:SSZ`");
        }
        let number = |from: usize| -> i64 { text[from..from + 2].parse::<i64>().unwrap_or(-1) };
        let (month, day) = (number(5), number(8));
        let (hour, minute, second) = (number(11), number(14), number(17));
        if !(1..=12).contains(&month) {
            return Err("its month is not 01 to 12");
        }
        if !(1..=31).contains(&day) {
            return Err("its day is not 01 to 31");
        }
        if !(0..=23).contains(&hour) {
            return Err("its hour is not 00 to 23");
        }
        if !(0..=59).contains(&minute) {
            return Err("its minute is not 00 to 59");
        }
        if !(0..=59).contains(&second) {
            return Err("its second is not 00 to 59");
        }
        Ok(Stamp(text.to_owned()))
    }

    /// The stamp's text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Stamp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a caller says about the note it is adding.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Draft {
    /// Where on the timeline, in seconds.
    pub at: f64,
    /// What is wrong.
    pub problem: String,
    /// A picture of the frame, named from the project's folder.
    pub screenshot: Option<String>,
    /// The file the note is about.
    pub media: Option<Media>,
}

/// What a caller changes about a note it already has.
///
/// An `Option` that is `None` leaves the field alone, which is what makes a
/// patch a patch: a note's problem text can be corrected without its position
/// or its screenshot moving.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Patch {
    /// Where on the timeline, in seconds.
    pub at: Option<f64>,
    /// What is wrong.
    pub problem: Option<String>,
    /// `None` keeps the screenshot, `Some(None)` takes it off, and
    /// `Some(Some(path))` puts another one there.
    pub screenshot: Option<Option<String>>,
    /// Whether the note has been dealt with.
    pub status: Option<Status>,
}

/// A note that points at material that is not there any more.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Missing {
    /// The note that points at it.
    pub note: String,
    /// The media it points at, as the note recorded it.
    pub media: Media,
    /// Which of the two things went.
    pub why: Why,
    /// Where the bin holds that media now, when it holds it somewhere else.
    pub now: Option<String>,
}

/// Why the material a note points at is not there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    /// The project's media bin does not hold that media any more.
    NotInBin,
    /// The file the note recorded is not there any more.
    FileGone,
}

impl Why {
    /// The word for it, for a message and for a reply's own field.
    pub fn as_str(self) -> &'static str {
        match self {
            Why::NotInBin => "notInBin",
            Why::FileGone => "fileGone",
        }
    }
}

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "note {} points at media {} ({}), and ",
            self.note, self.media.id, self.media.path
        )?;
        match (self.why, &self.now) {
            (Why::NotInBin, _) => write!(
                f,
                "the project's media bin does not hold that media any more"
            ),
            (Why::FileGone, Some(now)) => {
                write!(
                    f,
                    "that file is not there any more - the bin holds it at {now} now"
                )
            }
            (Why::FileGone, None) => write!(f, "that file is not there any more"),
        }
    }
}

/// Why a project's review file was not accepted, or a note was not changed.
/// Nothing is written when one of these comes back.
#[derive(Debug, thiserror::Error)]
pub enum Fail {
    /// Text that is not JSON.
    #[error("the review file is not JSON: {why}")]
    BadJson {
        /// Told by the parser, with the line and the column.
        why: String,
    },
    /// JSON that is not the object this format is.
    #[error("the review file is {found}, and it has to be a JSON object")]
    BadShape {
        /// What was there instead.
        found: &'static str,
    },
    /// A file that does not say what it is.
    #[error(
        "the review file does not say which format it is: the `concat-review` key is missing, and \
         a file this crate did not write is not one it reads"
    )]
    NoVersion,
    /// A version that is not a number.
    #[error("the review file's version is {found}, and it has to be a whole number")]
    BadVersion {
        /// What the version field held.
        found: String,
    },
    /// A format this build does not read.
    #[error(
        "the review file is version {found}, and this build reads version {known}: a newer Concat \
         wrote it, and reading it as this one would lose what that one added"
    )]
    Version {
        /// The version the file says.
        found: u64,
        /// The version this build writes and reads.
        known: u64,
    },
    /// The id counter, which has to be a whole number.
    #[error("the review file's `next` is {found}, and it has to be a whole number from 1")]
    BadNext {
        /// What the counter held.
        found: String,
    },
    /// A `notes` field that is not a list.
    #[error("the review file's `notes` is {found}, and it has to be a list of notes")]
    BadNotes {
        /// What was there instead.
        found: &'static str,
    },
    /// A list entry that is not a note.
    #[error("{note} is {found}, and a note is a JSON object")]
    BadNote {
        /// Which note, counting from one.
        note: String,
        /// What was there instead.
        found: &'static str,
    },
    /// An id that is not one.
    #[error(
        "{note}'s id is {id:?}, and an id is `n` and a number - `n1`, `n2` - because that is what \
         this crate mints"
    )]
    BadId {
        /// Which note.
        note: String,
        /// The id it held.
        id: String,
    },
    /// The same id, twice.
    #[error("note {at} of the review file is {id}, and note {first} is {id} as well")]
    DuplicateId {
        /// The id they share.
        id: String,
        /// Which note had it first, counting from one.
        first: usize,
        /// Which note repeated it, counting from one.
        at: usize,
    },
    /// A time that is not a time.
    #[error(
        "{note}'s `at` is {found}, and it has to be a number of seconds from the start of the \
         timeline"
    )]
    BadAt {
        /// Which note.
        note: String,
        /// What the field held.
        found: String,
    },
    /// A note with nothing wrong in it.
    #[error("{note}'s `problem` is empty, and a note with nothing wrong with it is not a note")]
    EmptyProblem {
        /// Which note.
        note: String,
    },
    /// A problem that is not text.
    #[error("{note}'s `problem` is {found}, and it has to be text")]
    BadProblem {
        /// Which note.
        note: String,
        /// What the field held.
        found: String,
    },
    /// A screenshot named from somewhere else.
    #[error(
        "{note}'s `screenshot` is {path:?}, and a screenshot is named from the project's own \
         folder: an absolute path ties the project to the machine that wrote it"
    )]
    AbsoluteScreenshot {
        /// Which note.
        note: String,
        /// The path it held.
        path: String,
    },
    /// A screenshot path that is not one.
    #[error("{note}'s `screenshot` is {path:?}, and {why}")]
    BadScreenshot {
        /// Which note.
        note: String,
        /// The path it held.
        path: String,
        /// What is wrong with it.
        why: &'static str,
    },
    /// A media reference that is not one.
    #[error("{note}'s `media` is {why}")]
    BadMedia {
        /// Which note.
        note: String,
        /// What is wrong with it.
        why: &'static str,
    },
    /// A status that is not one of the two.
    #[error("{note}'s `status` is {found:?}, and a status is `open` or `done`")]
    BadStatus {
        /// Which note.
        note: String,
        /// What the field held.
        found: String,
    },
    /// A time that is not a time.
    #[error(
        "{note}'s `{field}` is {found:?}, and it has to be `YYYY-MM-DDTHH:MM:SSZ` in UTC: {why}"
    )]
    BadStamp {
        /// Which note.
        note: String,
        /// Which of the two times.
        field: &'static str,
        /// What the field held.
        found: String,
        /// What is wrong with it.
        why: &'static str,
    },
    /// An id no note has.
    #[error("no note {id}: this project's review file holds {notes} note(s)")]
    NoSuchNote {
        /// The id asked for.
        id: String,
        /// How many notes there are.
        notes: usize,
    },
}

/// What a JSON value is, for a refusal that says what was there.
fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// The number in an id, for the order notes are shown in; zero for an id that
/// is not one, which parsing has already refused.
fn id_number(id: &str) -> u64 {
    id.strip_prefix('n')
        .and_then(|digits| digits.parse::<u64>().ok())
        .unwrap_or(0)
}

/// Whether `id` is `n` and a number, which is what this crate mints.
fn check_id(note: &str, id: &str) -> Result<(), Fail> {
    let shaped = id.strip_prefix('n').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    }) && id_number(id) > 0;
    if shaped {
        Ok(())
    } else {
        Err(Fail::BadId {
            note: note.to_owned(),
            id: id.to_owned(),
        })
    }
}

/// Whether `at` is an instant a note can be at.
fn check_at(note: &str, at: f64) -> Result<(), Fail> {
    if at.is_finite() && at >= 0.0 {
        Ok(())
    } else {
        Err(Fail::BadAt {
            note: note.to_owned(),
            found: format!("{at}"),
        })
    }
}

/// Whether `problem` says anything.
fn check_problem(note: &str, problem: &str) -> Result<(), Fail> {
    if problem.trim().is_empty() {
        Err(Fail::EmptyProblem {
            note: note.to_owned(),
        })
    } else {
        Ok(())
    }
}

/// Whether `path` is a screenshot the project can carry.
///
/// Absolute is refused however it is written on either platform - `D:\…`,
/// `\\server\…`, `/home/…` - because a path that names a machine is a project
/// that only opens on that machine; `..` is refused because it walks out of
/// the folder the path is supposed to be relative to.
fn check_screenshot(note: &str, path: &str) -> Result<(), Fail> {
    let absolute = path.starts_with('/')
        || path.starts_with('\\')
        || path.get(1..2) == Some(":")
        || std::path::Path::new(path).is_absolute();
    if absolute {
        return Err(Fail::AbsoluteScreenshot {
            note: note.to_owned(),
            path: path.to_owned(),
        });
    }
    let refused = |why: &'static str| {
        Err(Fail::BadScreenshot {
            note: note.to_owned(),
            path: path.to_owned(),
            why,
        })
    };
    if path.trim().is_empty() {
        return refused("an empty path names nothing - take the screenshot off instead");
    }
    if path.split(['/', '\\']).any(|part| part == "..") {
        return refused("`..` walks out of the project's folder, and a screenshot is inside it");
    }
    Ok(())
}

/// Whether `media` names a file at all.
fn check_media(note: &str, media: &Media) -> Result<(), Fail> {
    if media.id.trim().is_empty() {
        return Err(Fail::BadMedia {
            note: note.to_owned(),
            why: "empty where it has to name the bin's id for the file",
        });
    }
    if media.path.trim().is_empty() {
        return Err(Fail::BadMedia {
            note: note.to_owned(),
            why: "a media with no path: nothing would be checked for being gone",
        });
    }
    Ok(())
}

/// One note as the file writes it: every field, absent ones as `null`.
fn note_json(note: &Note) -> Value {
    let mut fields = Map::new();
    fields.insert("id".to_owned(), Value::from(note.id.clone()));
    fields.insert("at".to_owned(), Value::from(note.at));
    fields.insert("problem".to_owned(), Value::from(note.problem.clone()));
    fields.insert(
        "screenshot".to_owned(),
        match &note.screenshot {
            Some(path) => Value::from(path.clone()),
            None => Value::Null,
        },
    );
    fields.insert(
        "media".to_owned(),
        match &note.media {
            Some(media) => {
                let mut pair = Map::new();
                pair.insert("id".to_owned(), Value::from(media.id.clone()));
                pair.insert("path".to_owned(), Value::from(media.path.clone()));
                Value::Object(pair)
            }
            None => Value::Null,
        },
    );
    fields.insert("status".to_owned(), Value::from(note.status.as_str()));
    fields.insert("created".to_owned(), Value::from(note.created.as_str()));
    fields.insert("updated".to_owned(), Value::from(note.updated.as_str()));
    Value::Object(fields)
}

/// One note as the file reads it, refused by name when it is not one.
///
/// A field the file does not have is what this build writes for "nothing":
/// `screenshot` and `media` are `null`, and neither is required. A file
/// written by hand without them reads as a note without them, which is the
/// lenient half of reading a format; everything else is strict.
fn note_of(value: &Value, index: usize) -> Result<Note, Fail> {
    let numbered = format!("note {}", index + 1);
    let Some(fields) = value.as_object() else {
        return Err(Fail::BadNote {
            note: numbered,
            found: kind_of(value),
        });
    };
    let id = match fields.get("id") {
        Some(Value::String(id)) => id.clone(),
        Some(other) => {
            return Err(Fail::BadId {
                note: numbered,
                id: other.to_string(),
            });
        }
        None => {
            return Err(Fail::BadId {
                note: numbered,
                id: String::new(),
            });
        }
    };
    let note = format!("note {id}");
    check_id(&note, &id)?;
    let at = match fields.get("at") {
        Some(value) => value
            .as_f64()
            .filter(|at| at.is_finite() && *at >= 0.0)
            .ok_or_else(|| Fail::BadAt {
                note: note.clone(),
                found: value.to_string(),
            })?,
        None => {
            return Err(Fail::BadAt {
                note,
                found: "absent".to_owned(),
            });
        }
    };
    let problem = match fields.get("problem") {
        Some(Value::String(problem)) => problem.clone(),
        Some(other) => {
            return Err(Fail::BadProblem {
                note,
                found: other.to_string(),
            });
        }
        None => {
            return Err(Fail::BadProblem {
                note,
                found: "absent".to_owned(),
            });
        }
    };
    check_problem(&note, &problem)?;
    let screenshot = match fields.get("screenshot") {
        None | Some(Value::Null) => None,
        Some(Value::String(path)) => {
            check_screenshot(&note, path)?;
            Some(path.clone())
        }
        Some(other) => {
            return Err(Fail::BadScreenshot {
                note,
                path: other.to_string(),
                why: "a screenshot is a path, and this is not one",
            });
        }
    };
    let media = match fields.get("media") {
        None | Some(Value::Null) => None,
        Some(Value::Object(pair)) => {
            let text = |field: &str, missing: &'static str| -> Result<String, Fail> {
                match pair.get(field) {
                    Some(Value::String(text)) if !text.trim().is_empty() => Ok(text.clone()),
                    _ => Err(Fail::BadMedia {
                        note: note.clone(),
                        why: missing,
                    }),
                }
            };
            let media = Media {
                id: text("id", "empty where it has to name the bin's id for the file")?,
                path: text(
                    "path",
                    "a media with no path: nothing would be checked for being gone",
                )?,
            };
            check_media(&note, &media)?;
            Some(media)
        }
        Some(_) => {
            return Err(Fail::BadMedia {
                note,
                why: "not an object of `id` and `path`",
            });
        }
    };
    let status = match fields.get("status") {
        Some(Value::String(word)) => Status::parse(word).ok_or_else(|| Fail::BadStatus {
            note: note.clone(),
            found: word.clone(),
        })?,
        Some(other) => {
            return Err(Fail::BadStatus {
                note,
                found: other.to_string(),
            });
        }
        None => Status::Open,
    };
    let time = |field: &'static str| -> Result<Stamp, Fail> {
        let found = match fields.get(field) {
            Some(Value::String(text)) => text.clone(),
            Some(other) => other.to_string(),
            None => {
                return Err(Fail::BadStamp {
                    note: note.clone(),
                    field,
                    found: "absent".to_owned(),
                    why: "a note says when it was made and when it changed",
                });
            }
        };
        Stamp::parse(&found).map_err(|why| Fail::BadStamp {
            note: note.clone(),
            field,
            found: found.clone(),
            why,
        })
    };
    Ok(Note {
        id,
        at,
        problem,
        screenshot,
        media,
        status,
        created: time("created")?,
        updated: time("updated")?,
    })
}

/// The civil date `days` after 1970 began, as (year, month, day), in the
/// arithmetic of the proleptic Gregorian calendar.
///
/// Howard Hinnant's `civil_from_days`, which is exact for every day a clock
/// can hand out and uses no table and no calendar library.
fn civil(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_of_year = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_of_year + 2) / 5 + 1;
    let month = if month_of_year < 10 {
        month_of_year + 3
    } else {
        month_of_year - 9
    };
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(seconds: i64) -> Stamp {
        Stamp::unix(seconds)
    }

    fn review_with_three() -> Review {
        let mut review = Review::new();
        for (at, problem) in [(20.0, "第一处"), (5.5, "第二处"), (12.0, "第三处")] {
            review
                .add(
                    Draft {
                        at,
                        problem: problem.to_owned(),
                        ..Draft::default()
                    },
                    stamp(1_800_000_000),
                )
                .expect("a note");
        }
        review
    }

    #[test]
    fn a_review_reads_back_exactly_as_it_was_written() {
        let mut review = review_with_three();
        review
            .add(
                Draft {
                    at: 1.25,
                    problem: "有回声".to_owned(),
                    screenshot: Some("review/n4.png".to_owned()),
                    media: Some(Media {
                        id: "m1".to_owned(),
                        path: "media/talk.mp4".to_owned(),
                    }),
                },
                stamp(1_800_000_060),
            )
            .expect("a note about a file");

        let text = review.to_text();
        let read = Review::parse(&text).expect("what this crate wrote");
        assert_eq!(read, review);
        assert_eq!(
            read.to_text(),
            text,
            "and writing it again is the same file"
        );
        assert!(text.contains("\"concat-review\": 1"), "{text}");
        assert!(text.contains("\"next\": 5"), "{text}");
    }

    #[test]
    fn the_ids_are_minted_in_order_and_a_deleted_one_is_never_handed_out_again() {
        let mut review = review_with_three();
        assert_eq!(
            review
                .notes()
                .iter()
                .map(|n| n.id.as_str())
                .collect::<Vec<_>>(),
            ["n1", "n2", "n3"]
        );
        review.remove("n2").expect("it is there");
        let id = review
            .add(
                Draft {
                    at: 0.0,
                    problem: "新的".to_owned(),
                    ..Draft::default()
                },
                stamp(1_800_000_060),
            )
            .expect("a note");
        assert_eq!(id, "n4", "n2 was talked about and stays nobody else's");

        // And it survives the file: the counter is written down.
        let mut read = Review::parse(&review.to_text()).expect("what this crate wrote");
        assert_eq!(
            read.add(
                Draft {
                    at: 0.0,
                    problem: "再一条".to_owned(),
                    ..Draft::default()
                },
                stamp(1_800_000_060),
            )
            .expect("a note"),
            "n5"
        );
    }

    #[test]
    fn a_file_whose_counter_is_behind_its_notes_gets_it_caught_up() {
        let text = r#"{
            "concat-review": 1,
            "next": 2,
            "notes": [
                { "id": "n7", "at": 1.0, "problem": "x", "status": "open",
                  "created": "2026-12-06T10:00:00Z", "updated": "2026-12-06T10:00:00Z" }
            ]
        }"#;
        let mut review = Review::parse(text).expect("a hand-written file");
        assert_eq!(
            review
                .add(
                    Draft {
                        at: 2.0,
                        problem: "y".to_owned(),
                        ..Draft::default()
                    },
                    stamp(0),
                )
                .expect("a note"),
            "n8"
        );
    }

    #[test]
    fn the_notes_are_shown_by_where_they_are_on_the_timeline() {
        let review = review_with_three();
        assert_eq!(
            review
                .sorted()
                .iter()
                .map(|note| (note.at, note.problem.as_str()))
                .collect::<Vec<_>>(),
            [(5.5, "第二处"), (12.0, "第三处"), (20.0, "第一处")]
        );
        // Two at the same instant keep the order they were minted in.
        let mut review = Review::new();
        for problem in ["先", "后"] {
            review
                .add(
                    Draft {
                        at: 3.0,
                        problem: problem.to_owned(),
                        ..Draft::default()
                    },
                    stamp(0),
                )
                .expect("a note");
        }
        assert_eq!(
            review
                .sorted()
                .iter()
                .map(|note| note.id.as_str())
                .collect::<Vec<_>>(),
            ["n1", "n2"]
        );
    }

    #[test]
    fn a_note_that_says_nothing_about_what_is_wrong_is_refused_by_name() {
        let mut review = Review::new();
        let fail = review
            .add(
                Draft {
                    at: 1.0,
                    problem: "   ".to_owned(),
                    ..Draft::default()
                },
                stamp(0),
            )
            .expect_err("a blank problem");
        let said = fail.to_string();
        assert!(
            said.contains("note n1") && said.contains("problem"),
            "{said}"
        );
        assert!(review.is_empty(), "nothing was added");
        // And the counter did not move: the note that is added next is n1.
        assert_eq!(
            review
                .add(
                    Draft {
                        at: 1.0,
                        problem: "有问题".to_owned(),
                        ..Draft::default()
                    },
                    stamp(0),
                )
                .expect("a note"),
            "n1"
        );
    }

    #[test]
    fn a_time_that_is_not_a_time_is_refused_by_name() {
        let mut review = Review::new();
        for at in [f64::NAN, f64::INFINITY, -1.0] {
            let said = review
                .add(
                    Draft {
                        at,
                        problem: "x".to_owned(),
                        ..Draft::default()
                    },
                    stamp(0),
                )
                .expect_err("not a time")
                .to_string();
            assert!(said.contains("note n1") && said.contains("`at`"), "{said}");
        }
        // The file's own `at` is read the same way.
        let fail = Review::parse(
            r#"{"concat-review":1,"notes":[
                {"id":"n1","at":"12","problem":"x","status":"open",
                 "created":"2026-12-06T10:00:00Z","updated":"2026-12-06T10:00:00Z"}]}"#,
        )
        .expect_err("`at` is text");
        assert!(fail.to_string().contains("note n1"), "{fail}");
        assert!(fail.to_string().contains("`at`"), "{fail}");
    }

    #[test]
    fn a_screenshot_is_named_from_the_project_and_never_absolutely() {
        let absolute = [
            "D:\\cut\\shot.png",
            "C:/cut/shot.png",
            "\\\\server\\share\\shot.png",
            "/home/person/shot.png",
        ];
        for path in absolute {
            let fail = check_screenshot("note n1", path).expect_err("an absolute path");
            assert!(
                fail.to_string().contains("note n1") && fail.to_string().contains("absolute"),
                "{fail}"
            );
        }
        let escaping = check_screenshot("note n1", "../elsewhere/shot.png").expect_err("a `..`");
        assert!(escaping.to_string().contains("note n1"), "{escaping}");
        for path in ["review/n1.png", "审片\\第一版 截图.png"] {
            check_screenshot("note n1", path).expect("a path inside the folder");
        }
    }

    #[test]
    fn a_file_of_another_version_or_of_no_version_is_refused() {
        let newer = r#"{"concat-review": 2, "notes": []}"#;
        let fail = Review::parse(newer).expect_err("version 2");
        let said = fail.to_string();
        assert!(
            said.contains("version 2") && said.contains("version 1"),
            "{said}"
        );

        let unknown = r#"{"version": 1, "notes": []}"#;
        let fail = Review::parse(unknown).expect_err("no key");
        assert!(fail.to_string().contains("concat-review"), "{fail}");

        let not_json = "{\"concat-review\": 1, ";
        let fail = Review::parse(not_json).expect_err("not JSON");
        let said = fail.to_string();
        assert!(said.contains("not JSON") && said.contains("line"), "{said}");

        let not_an_object = "[1, 2, 3]";
        let fail = Review::parse(not_an_object).expect_err("a list");
        assert!(fail.to_string().contains("a list"), "{fail}");
    }

    #[test]
    fn two_notes_with_one_id_are_refused_and_the_second_one_is_named() {
        let text = r#"{"concat-review":1,"notes":[
            {"id":"n1","at":1.0,"problem":"a","status":"open",
             "created":"2026-12-06T10:00:00Z","updated":"2026-12-06T10:00:00Z"},
            {"id":"n1","at":2.0,"problem":"b","status":"open",
             "created":"2026-12-06T10:00:00Z","updated":"2026-12-06T10:00:00Z"}]}"#;
        let fail = Review::parse(text).expect_err("the same id twice");
        let said = fail.to_string();
        assert!(said.contains("note 2") && said.contains("note 1"), "{said}");
        assert!(said.contains("n1"), "{said}");
    }

    #[test]
    fn a_status_that_is_not_open_or_done_is_refused() {
        let text = r#"{"concat-review":1,"notes":[
            {"id":"n1","at":1.0,"problem":"a","status":"maybe",
             "created":"2026-12-06T10:00:00Z","updated":"2026-12-06T10:00:00Z"}]}"#;
        let fail = Review::parse(text).expect_err("not a status");
        let said = fail.to_string();
        assert!(said.contains("note n1") && said.contains("maybe"), "{said}");
        assert!(said.contains("`open` or `done`"), "{said}");
    }

    #[test]
    fn a_stamp_is_utc_to_the_second_and_reads_the_same_on_any_machine() {
        assert_eq!(Stamp::unix(0).as_str(), "1970-01-01T00:00:00Z");
        assert_eq!(Stamp::unix(1_700_000_000).as_str(), "2023-11-14T22:13:20Z");
        assert_eq!(Stamp::unix(1_800_000_000).as_str(), "2027-01-15T08:00:00Z");
        assert_eq!(
            Stamp::parse("2027-01-15T08:00:00Z").expect("what unix writes"),
            Stamp::unix(1_800_000_000)
        );
        assert!(Stamp::parse("2027-01-15 08:00:00Z").is_err());
        assert!(Stamp::parse("2027-13-15T08:00:00Z").is_err());
        assert!(Stamp::parse("2027-01-15T24:00:00Z").is_err());
        assert!(Stamp::parse("2027-01-15T08:00:00+08:00").is_err());
    }

    #[test]
    fn a_note_is_changed_and_stamped_and_left_alone_where_the_patch_is_silent() {
        let mut review = review_with_three();
        let before = review.get("n1").expect("the first").clone();
        let after = review
            .update(
                "n1",
                Patch {
                    problem: Some("改好的问题".to_owned()),
                    ..Patch::default()
                },
                stamp(1_800_001_000),
            )
            .expect("a change");
        assert_eq!(after.problem, "改好的问题");
        assert_eq!(after.at, before.at, "the position was not asked to move");
        assert_eq!(after.status, Status::Open);
        assert_eq!(after.created, before.created);
        assert_eq!(after.updated, stamp(1_800_001_000));

        // A screenshot can be put on and taken off.
        let with = review
            .update(
                "n1",
                Patch {
                    screenshot: Some(Some("review/n1.png".to_owned())),
                    ..Patch::default()
                },
                stamp(0),
            )
            .expect("a screenshot");
        assert_eq!(with.screenshot.as_deref(), Some("review/n1.png"));
        let without = review
            .update(
                "n1",
                Patch {
                    screenshot: Some(None),
                    ..Patch::default()
                },
                stamp(0),
            )
            .expect("no screenshot");
        assert_eq!(without.screenshot, None);
    }

    #[test]
    fn a_refused_change_changes_nothing() {
        let mut review = review_with_three();
        let before = review.clone();
        for patch in [
            Patch {
                problem: Some(" ".to_owned()),
                ..Patch::default()
            },
            Patch {
                at: Some(-3.0),
                ..Patch::default()
            },
            Patch {
                screenshot: Some(Some("D:\\shot.png".to_owned())),
                ..Patch::default()
            },
        ] {
            review.update("n1", patch, stamp(0)).expect_err("refused");
            assert_eq!(review, before, "nothing was written");
        }
        let fail = review
            .update("n9", Patch::default(), stamp(0))
            .expect_err("no such note");
        let said = fail.to_string();
        assert!(said.contains("n9") && said.contains("3 note"), "{said}");
    }

    #[test]
    fn a_note_is_marked_done_and_opened_again() {
        let mut review = review_with_three();
        let done = review
            .set_status("n2", Status::Done, stamp(1_800_002_000))
            .expect("a status");
        assert_eq!(done.status, Status::Done);
        assert_eq!(done.updated, stamp(1_800_002_000));
        // Marking it done again is doing it once: the stamp does not move.
        let again = review
            .set_status("n2", Status::Done, stamp(1_800_003_000))
            .expect("a status");
        assert_eq!(again.updated, stamp(1_800_002_000));
        let reopened = review
            .set_status("n2", Status::Open, stamp(1_800_004_000))
            .expect("a status");
        assert_eq!(reopened.status, Status::Open);
        assert_eq!(reopened.updated, stamp(1_800_004_000));

        // And it is in the file that way.
        let mut read = Review::parse(&review.to_text()).expect("what this crate wrote");
        assert_eq!(read.get("n2").map(|note| note.status), Some(Status::Open));
        read.set_status("n2", Status::Done, stamp(0))
            .expect("a status");
        assert_eq!(read.get("n2").map(|note| note.status), Some(Status::Done));
    }

    #[test]
    fn a_note_pointing_at_media_is_missing_when_the_bin_or_the_file_has_gone() {
        let mut review = Review::new();
        for (problem, id, path) in [
            ("在项目里", "m1", "media/talk.mp4"),
            ("被移出素材箱", "m2", "media/gone.mp4"),
            ("文件被挪走", "m3", "media/moved.mp4"),
            ("没有素材", "m4", "media/other.mp4"),
        ] {
            let media = (problem != "没有素材").then(|| Media {
                id: id.to_owned(),
                path: path.to_owned(),
            });
            review
                .add(
                    Draft {
                        at: 1.0,
                        problem: problem.to_owned(),
                        screenshot: None,
                        media,
                    },
                    stamp(0),
                )
                .expect("a note");
        }
        let mut bin = BTreeMap::new();
        bin.insert("m1".to_owned(), "media/talk.mp4".to_owned());
        bin.insert("m3".to_owned(), "media/elsewhere/moved.mp4".to_owned());
        let there = |path: &str| path != "media/gone.mp4" && path != "media/moved.mp4";
        let missing = review.missing(&bin, there);

        assert_eq!(missing.len(), 2, "{missing:?}");
        assert_eq!(
            (missing[0].note.as_str(), missing[0].why),
            ("n2", Why::NotInBin)
        );
        assert_eq!(missing[0].media.id, "m2");
        let said = missing[0].to_string();
        assert!(
            said.contains("note n2") && said.contains("m2") && said.contains("gone.mp4"),
            "{said}"
        );

        assert_eq!(
            (missing[1].note.as_str(), missing[1].why),
            ("n3", Why::FileGone)
        );
        assert_eq!(
            missing[1].now.as_deref(),
            Some("media/elsewhere/moved.mp4"),
            "and it says where the bin holds it now"
        );
        let said = missing[1].to_string();
        assert!(said.contains("note n3") && said.contains("m3"), "{said}");
        assert!(said.contains("media/elsewhere/moved.mp4"), "{said}");
    }

    #[test]
    fn a_note_with_no_media_is_never_missing_anything() {
        let review = review_with_three();
        assert!(review.missing(&BTreeMap::new(), |_| false).is_empty());
    }
}
