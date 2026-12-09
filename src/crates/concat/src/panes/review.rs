// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The review notes panel: what a person watching the cut says is wrong with
//! it, written down against the playhead and kept in the project's folder.
//!
//! A note is not an edit. `vedit_editorial::review` says what one is - a time,
//! a problem in the person's own words, optionally a picture and the file it
//! is about, and whether it has been dealt with - and keeps the whole list in
//! [`review::FILE`] beside `project.concat`. This pane is the window on that
//! file: it reads it, adds to it, changes it, and writes it back whole, the
//! way the API's own `review.notes` does (`concat-api`, `review_notes`).
//!
//! Nothing here goes through the API's socket. The file is written by the
//! window itself, exactly as `panes::analysis` opens the speech models itself
//! rather than asking the window's own automation port to: the crate is the
//! one definition of the format, and a second reader of a file two processes
//! may write is a way for the two to disagree.
//!
//! # Why it is not in the undo stack
//!
//! A note is not a change to the document: `project.concat` does not hold it,
//! `project.save` neither writes it nor reads it, and undoing an edit does not
//! touch it. [`Studio::apply`] is therefore never called from here, and the
//! only file this pane writes is the sidecar. That is what lets a note outlive
//! the edit it complains about, and what makes "undo" mean one thing and only
//! one thing in this window.
//!
//! # The file is read, not remembered
//!
//! The panel reads the file when it opens, and again whenever the project it
//! is showing changes, so a file edited by hand or by an agent through the API
//! is what the panel shows rather than a copy from an earlier session. It is
//! written whole on every change, before the panel says the change happened: a
//! panel that said "saved" about something only in memory is a lie the next
//! session finds out.
//!
//! # The material under a note
//!
//! A note added here records the file the playhead was over, when there is
//! one: the bin's id for it and the path the project had it at. That is what
//! lets [`Review::missing`] tell the person, later, that the file a note talks
//! about is not there any more - by naming the note and the file, in the
//! crate's own sentence, rather than by counting them. `screenshot` is not
//! offered: a still would have to be written somewhere, and this panel has no
//! place to put one, so the field stays empty rather than pretending.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use vedit_editorial::review::{self, Draft, Missing, Patch, Review, Stamp, Status};

use crate::doc_view;
use crate::i18n::{t, tf};
use crate::panes::Activity;
use crate::studio::Studio;
use crate::ui::{ReviewData, ReviewRowData};

/// Everything that can happen to the panel.
#[derive(Debug)]
pub enum ReviewMsg {
    /// Open the panel, or put it away when it is up.
    Toggle,
    /// The card's close button.
    Close,
    /// The field's words, as typed: the new note's, or the selected one's.
    Text(String),
    /// Write a note down at the playhead, with what is in the field.
    Add,
    /// A note clicked: the playhead goes to it and the field holds its words.
    Select(i32),
    /// Back to writing a new note, with the selection put down.
    Clear,
    /// Write the field's words into the selected note.
    Save,
    /// Mark the selected note done, or open it again.
    Status,
    /// Take the selected note out of the file.
    Remove,
    /// The project was opened again: read its sidecar, even when it is the
    /// same folder as before. A panel left up across a close and an open
    /// shows the file as it is now, not as it was when it was last read.
    Reload,
}

/// The panel: the notes of the project it is on, and the words being written.
#[derive(Default)]
pub struct ReviewPane {
    open: bool,
    /// The folder the notes below came from. A panel left up across a project
    /// change reads the new project's file rather than showing the old one's.
    folder: Option<String>,
    review: Review,
    /// The project's bin when the file was read: the id of each file and the
    /// path it was at, which is what a note's material is judged against.
    bin: BTreeMap<String, String>,
    /// The notes whose material is not there any more, in the crate's own
    /// words. Recomputed when the file is read and after every change.
    missing: Vec<Missing>,
    /// What the field holds: a note being written, or the selected note's
    /// words while it is being changed.
    text: String,
    /// The note being changed, by its id.
    selected: Option<String>,
    /// A refusal, in the words of what refused.
    message: String,
    /// Why the panel must not write the file, when it must not: what is there
    /// is not a file this build reads, so it may hold notes a build that does
    /// read it wrote, and a whole-file write from here would throw them away.
    unread: Option<String>,
}

impl ReviewPane {
    /// Whether the panel is up.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Applies one message.
    pub fn update(&mut self, msg: ReviewMsg, studio: &mut Studio) {
        // The project the panel is on may have changed under it, and its file
        // is what this message is about.
        self.fresh(studio);
        match msg {
            ReviewMsg::Toggle => {
                if self.open {
                    self.close();
                } else {
                    self.open(studio);
                }
            }
            ReviewMsg::Close => self.close(),
            ReviewMsg::Text(text) => self.text = text,
            ReviewMsg::Clear => {
                self.selected = None;
                self.text.clear();
            }
            ReviewMsg::Select(index) => {
                let Some(id) = usize::try_from(index)
                    .ok()
                    .and_then(|index| self.review.sorted().get(index).map(|note| note.id.clone()))
                else {
                    return;
                };
                let Some(note) = self.review.get(&id).cloned() else {
                    return;
                };
                self.text = note.problem.clone();
                self.selected = Some(id.clone());
                studio.seek(note.at as f32);
                log::info!(
                    "review: playhead to {:.3} s · note {id} · {}",
                    note.at,
                    cap(&note.problem, 120)
                );
            }
            ReviewMsg::Add => self.add(studio),
            ReviewMsg::Save => self.save(studio),
            ReviewMsg::Status => self.status(studio),
            ReviewMsg::Remove => self.remove(studio),
            ReviewMsg::Reload => {
                self.reload(studio);
                log::info!(
                    "review: the file was read again · {} note(s), {} open",
                    self.review.len(),
                    self.open_notes()
                );
            }
        }
    }

    /// What the panel shows above its list.
    pub fn data(&self) -> ReviewData {
        let count = self.review.len();
        let open = self.open_notes();
        let words = !self.text.trim().is_empty();
        let status = self
            .selected
            .as_deref()
            .and_then(|id| self.review.get(id))
            .map(|note| match note.status {
                Status::Open => t("review.markDone"),
                Status::Done => t("review.reopen"),
            });
        ReviewData {
            open: self.open,
            text: self.text.as_str().into(),
            selected: self.selected.is_some(),
            empty: if count == 0 {
                t("review.empty").into()
            } else {
                "".into()
            },
            note: if count == 0 {
                "".into()
            } else {
                tf("review.count", &[&count, &open]).into()
            },
            message: self.message.as_str().into(),
            status_label: status.unwrap_or_default().into(),
            can_add: words && self.selected.is_none(),
            can_save: words && self.selected.is_some(),
        }
    }

    /// The notes nobody has dealt with yet.
    fn open_notes(&self) -> usize {
        self.review
            .notes()
            .iter()
            .filter(|note| note.status == Status::Open)
            .count()
    }

    /// The notes as the panel lists them, in time order - the order the
    /// crate's [`Review::sorted`] gives, which is the order a person watches.
    pub fn rows(&self) -> Vec<ReviewRowData> {
        self.review
            .sorted()
            .iter()
            .map(|note| ReviewRowData {
                at: crate::format::running_time(note.at).into(),
                problem: note.problem.as_str().into(),
                state: match note.status {
                    Status::Open => t("review.open"),
                    Status::Done => t("review.done"),
                }
                .into(),
                done: note.status == Status::Done,
                // The crate names the note and the material; a note whose
                // material is all there says nothing.
                missing: self
                    .missing
                    .iter()
                    .find(|gone| gone.note == note.id)
                    .map(ToString::to_string)
                    .unwrap_or_default()
                    .into(),
                picked: self.selected.as_deref() == Some(note.id.as_str()),
            })
            .collect()
    }

    /// Shows the panel, on the project's notes as they are in the file now.
    fn open(&mut self, studio: &Studio) {
        if studio.session.is_none() {
            return;
        }
        self.open = true;
        self.reload(studio);
        log::info!(
            "review: the panel is up · {} note(s), {} open",
            self.review.len(),
            self.open_notes()
        );
    }

    fn close(&mut self) {
        self.open = false;
    }

    /// Reads the file again if the project the panel is on has changed: the
    /// notes of the project the person left are not the notes of this one.
    fn fresh(&mut self, studio: &Studio) {
        if self.folder.as_deref() != folder_of(studio).as_deref() {
            self.reload(studio);
        }
    }

    /// Reads the project's sidecar, or begins one; and the bin the notes are
    /// judged against.
    fn reload(&mut self, studio: &Studio) {
        self.bin.clear();
        self.missing.clear();
        self.selected = None;
        self.text.clear();
        let folder = folder_of(studio).map(PathBuf::from);
        self.folder = folder
            .as_ref()
            .map(|folder| folder.to_string_lossy().into_owned());
        let Some(folder) = folder else {
            // No project, no file: the panel holds nothing and writes nothing.
            self.review = Review::new();
            self.message.clear();
            self.unread = None;
            return;
        };
        self.bin = doc_view::bin(studio.committed())
            .map(|(id, media)| (id.to_string(), media.path.clone()))
            .collect();
        self.read(&folder);
        self.rejudge(&folder);
    }

    /// Reads the sidecar in `folder` into the panel.
    ///
    /// A file that cannot be read, or that is not one this build understands,
    /// leaves the panel holding nothing and writing nothing: the file may hold
    /// notes a newer build wrote, and a whole-file write from here would throw
    /// them away. The panel says so, in the crate's words, and carries on
    /// showing no notes rather than writing over what it did not understand.
    fn read(&mut self, folder: &Path) {
        self.review = Review::new();
        self.message.clear();
        self.unread = None;
        let file = folder.join(review::FILE);
        match std::fs::read_to_string(&file) {
            Ok(text) => match Review::parse(&text) {
                Ok(review) => self.review = review,
                Err(fail) => {
                    log::error!(
                        "review: {}: {fail}; nothing is shown or written",
                        file.display()
                    );
                    let why = tf("review.unreadable", &[&format!("{fail}")]);
                    self.message = why.clone();
                    self.unread = Some(why);
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                log::error!("review: {}: {error}", file.display());
                let why = tf("review.unreadable", &[&format!("{error}")]);
                self.message = why.clone();
                self.unread = Some(why);
            }
        }
    }

    /// What the notes point at that is not there any more, in the crate's
    /// words, asked of this project's folder.
    fn rejudge(&mut self, folder: &Path) {
        let bin = &self.bin;
        self.missing = self.review.missing(bin, |recorded| {
            let recorded = Path::new(recorded);
            if recorded.is_absolute() {
                recorded.exists()
            } else {
                folder.join(recorded).exists()
            }
        });
        if !self.missing.is_empty() {
            log::warn!(
                "review: {} note(s) point at material that is not there any more",
                self.missing.len()
            );
        }
    }

    /// Writes the whole sidecar, and says what happened.
    fn store(&mut self) -> Result<(), String> {
        // The file there now is not one this build reads: it may hold notes a
        // build that does read it wrote, and this panel cannot tell what a
        // write would throw away. It refuses, and says why.
        if let Some(why) = self.unread.clone() {
            log::error!("review: the file could not be read; nothing was written over it");
            return Err(why);
        }
        let Some(folder) = self.folder.clone().map(PathBuf::from) else {
            return Err(t("review.noProject"));
        };
        let file = folder.join(review::FILE);
        let text = self.review.to_text();
        std::fs::write(&file, text).map_err(|error| {
            let why = format!("{}: {error}", file.display());
            log::error!("review: {why}; the file was not written");
            tf("review.writeFailed", &[&why])
        })?;
        self.rejudge(&folder);
        Ok(())
    }

    /// `body`, then the file, then the panel: a change is written down before
    /// it is said, and a refusal writes nothing at all.
    fn commit(&mut self, what: &str, body: impl FnOnce(&mut Review, Stamp) -> Result<(), String>) {
        let mut review = std::mem::take(&mut self.review);
        let stamped = Stamp::unix(now_seconds());
        let result = body(&mut review, stamped);
        self.review = review;
        match result {
            Ok(()) => match self.store() {
                Ok(()) => {
                    self.message.clear();
                    log::info!(
                        "review: {what} · {} note(s), {} open",
                        self.review.len(),
                        self.open_notes()
                    );
                }
                Err(why) => self.message = why,
            },
            Err(why) => {
                log::warn!("review: {what} was refused: {why}");
                self.message = why;
            }
        }
    }

    /// Writes a note down at the playhead, about the file the playhead is on
    /// when there is one.
    fn add(&mut self, studio: &Studio) {
        let problem = self.text.trim().to_owned();
        if problem.is_empty() {
            self.message = t("review.needsText");
            return;
        }
        let at = f64::from(studio.playhead);
        let media = media_at(studio, at);
        let what = match &media {
            Some(media) => format!("note written down at {at:.3} s about {}", media.path),
            None => format!("note written down at {at:.3} s"),
        };
        self.commit(&what, |review, stamp| {
            review
                .add(
                    Draft {
                        at,
                        problem,
                        screenshot: None,
                        media,
                    },
                    stamp,
                )
                .map(|_| ())
                .map_err(|fail| format!("{fail}"))
        });
        if self.message.is_empty() {
            self.text.clear();
            self.selected = None;
        }
    }

    /// Writes the field's words into the selected note: its problem can be
    /// corrected, and nothing else about it moves.
    fn save(&mut self, _studio: &Studio) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let problem = self.text.trim().to_owned();
        if problem.is_empty() {
            self.message = t("review.needsText");
            return;
        }
        let what = format!("note {id} changed");
        self.commit(&what, |review, stamp| {
            review
                .update(
                    &id,
                    Patch {
                        problem: Some(problem),
                        ..Patch::default()
                    },
                    stamp,
                )
                .map(|_| ())
                .map_err(|fail| format!("{fail}"))
        });
    }

    /// Marks the selected note done, or opens it again.
    fn status(&mut self, _studio: &Studio) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let Some(note) = self.review.get(&id) else {
            return;
        };
        let (status, what) = match note.status {
            Status::Open => (Status::Done, format!("note {id} is done")),
            Status::Done => (Status::Open, format!("note {id} is open again")),
        };
        self.commit(&what, |review, stamp| {
            review
                .set_status(&id, status, stamp)
                .map(|_| ())
                .map_err(|fail| format!("{fail}"))
        });
    }

    /// Takes the selected note out of the file.
    fn remove(&mut self, _studio: &Studio) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let what = format!("note {id} removed");
        self.commit(&what, |review, _| {
            review
                .remove(&id)
                .map(|_| ())
                .map_err(|fail| format!("{fail}"))
        });
        if self.message.is_empty() {
            self.selected = None;
            self.text.clear();
        }
    }
}

/// The folder the open project is in, as the session names it.
fn folder_of(studio: &Studio) -> Option<String> {
    studio
        .session
        .as_ref()
        .map(|session| session.path().to_owned())
}

/// The file the playhead is over, when it is over one: the bin's id for it and
/// the path the project holds it at. The topmost lane with a file at that time
/// is the one on screen, so that is the one a note is about.
fn media_at(studio: &Studio, at: f64) -> Option<review::Media> {
    let doc = studio.committed();
    let mut found = None;
    for (_, clip) in doc_view::items(doc) {
        let (start, end) = (doc_view::start_s(clip), doc_view::end_s(clip));
        if !(start <= at && at < end) {
            continue;
        }
        let Some(id) = doc_view::media_id(clip) else {
            continue;
        };
        let Some(media) = doc_view::media(doc, id) else {
            continue;
        };
        found = Some(review::Media {
            id: id.to_string(),
            path: media.path.clone(),
        });
    }
    found
}

/// The seconds since 1970, for the stamp this change is written with.
fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// `text`, or its first `max` characters and an ellipsis, for the log.
fn cap(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut cut: String = text.chars().take(max).collect();
        cut.push('…');
        cut
    }
}

/// What a review message says in the log: the notes' own trail, kept here so
/// that `panes::activity` needs one line for this pane rather than a match of
/// its own - a registration point stays a place a capability hangs off.
///
/// The field's keystrokes, the row picked and the field being put down say
/// nothing: a keystroke is not the story, and picking a note is said where it
/// happens, with the note and the time it went to. Everything else is the
/// message's own name at Debug, which is what the folded activity trail makes
/// of any message a pane does not speak for.
pub(crate) fn activity(msg: &ReviewMsg) -> Option<Activity> {
    let name = match msg {
        ReviewMsg::Text(_) | ReviewMsg::Select(_) | ReviewMsg::Clear | ReviewMsg::Reload => {
            return None;
        }
        ReviewMsg::Toggle => "Toggle",
        ReviewMsg::Close => "Close",
        ReviewMsg::Add => "Add",
        ReviewMsg::Save => "Save",
        ReviewMsg::Status => "Status",
        ReviewMsg::Remove => "Remove",
    };
    Some(Activity {
        level: log::Level::Debug,
        line: format!("review: {name}"),
        burst: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A note with nothing in it is not written down: the field is what the
    /// panel has to say, and it says so without touching the file.
    #[test]
    fn a_note_needs_words() {
        let mut pane = ReviewPane::default();
        pane.text = "   ".to_owned();
        assert!(!pane.data().can_add);
        assert!(!pane.data().can_save);
        pane.text = "字挡住了脸".to_owned();
        assert!(pane.data().can_add);
        // Selecting a note turns the same field into that note's editor.
        pane.selected = Some("n1".to_owned());
        assert!(!pane.data().can_add);
        assert!(pane.data().can_save);
    }

    /// The count line and the empty notice are the panel's own words, and the
    /// rows come in the order the crate sorts notes into: by time.
    #[test]
    fn the_list_is_the_file_in_time_order() {
        let _language = crate::i18n::language_lock();
        let mut pane = ReviewPane::default();
        assert_eq!(pane.data().empty, t("review.empty"));
        assert_eq!(pane.data().note, "");
        let stamp = Stamp::unix(1_800_000_000);
        pane.review
            .add(
                Draft {
                    at: 9.0,
                    problem: "后面这句".to_owned(),
                    ..Draft::default()
                },
                stamp.clone(),
            )
            .expect("a note with words in it");
        pane.review
            .add(
                Draft {
                    at: 1.5,
                    problem: "前面这句".to_owned(),
                    ..Draft::default()
                },
                stamp,
            )
            .expect("a note with words in it");
        let rows = pane.rows();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].problem, "前面这句");
        assert_eq!(rows[1].problem, "后面这句");
        assert_eq!(rows[0].state, t("review.open"));
        assert_eq!(pane.data().note, tf("review.count", &[&2, &2]));
        assert_eq!(pane.data().empty, "");
    }

    /// A note whose material the bin has lost says which note and which file,
    /// in the crate's sentence - and one whose material is all there says
    /// nothing at all.
    #[test]
    fn a_note_about_a_file_the_project_lost_names_it() {
        let _language = crate::i18n::language_lock();
        let mut pane = ReviewPane::default();
        let stamp = Stamp::unix(1_800_000_000);
        pane.review
            .add(
                Draft {
                    at: 2.0,
                    problem: "口型对不上".to_owned(),
                    media: Some(review::Media {
                        id: "m1".to_owned(),
                        path: "media/talk.mp4".to_owned(),
                    }),
                    ..Draft::default()
                },
                stamp.clone(),
            )
            .expect("a note with words in it");
        pane.review
            .add(
                Draft {
                    at: 4.0,
                    problem: "字幕太快".to_owned(),
                    ..Draft::default()
                },
                stamp,
            )
            .expect("a note with words in it");
        // The bin no longer holds m1: the note that points at it is named.
        pane.bin.clear();
        let folder = std::path::Path::new(".");
        pane.rejudge(folder);
        let rows = pane.rows();
        assert_eq!(rows.len(), 2);
        assert!(!rows[0].missing.is_empty(), "the note about m1 is named");
        assert!(rows[0].missing.contains("n1"), "{}", rows[0].missing);
        assert!(rows[0].missing.contains("m1"), "{}", rows[0].missing);
        assert!(rows[1].missing.is_empty(), "a note about nothing is quiet");
    }

    /// A folder that goes away when the test ends, pass or fail: its name
    /// carries the process id and the thread's, so two tests running at once
    /// never share one.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "concat-review-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("a scratch folder");
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // Best effort: a leftover scratch must not fail a run that its
            // test already decided.
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A file this build cannot read is not written over: adding a note is
    /// refused, and the bytes on the disk are the ones that were there.
    #[test]
    fn an_unreadable_file_is_not_written_over() {
        let _language = crate::i18n::language_lock();
        let folder = Scratch::new("unreadable");
        let file = folder.0.join(review::FILE);
        let unreadable = b"{\"notes\":[this build does not know this file".to_vec();
        std::fs::write(&file, &unreadable).expect("a file to leave alone");

        let mut pane = ReviewPane::default();
        pane.folder = Some(folder.0.to_string_lossy().into_owned());
        pane.read(&folder.0);
        assert_eq!(
            pane.review.len(),
            0,
            "nothing is read from a file it cannot read"
        );
        assert!(
            !pane.message.is_empty(),
            "the panel says the file was not read"
        );
        assert!(pane.unread.is_some(), "and it will not write over it");

        // Adding a note writes the whole file, so it is refused before it
        // touches it.
        let problem = "字挡住了脸".to_owned();
        pane.commit("a note written down", |review, stamp| {
            review
                .add(
                    Draft {
                        at: 1.0,
                        problem,
                        ..Draft::default()
                    },
                    stamp,
                )
                .map(|_| ())
                .map_err(|fail| format!("{fail}"))
        });
        assert!(
            !pane.message.is_empty(),
            "the panel says the note was not written"
        );
        assert!(
            pane.store().is_err(),
            "the write is refused while the file is not one this build reads"
        );
        assert_eq!(
            std::fs::read(&file).expect("read"),
            unreadable,
            "the file's bytes are as they were"
        );
    }

    /// A file this build does read - or no file at all - is still written
    /// whole: the refusal above is about a file that was not read, not about
    /// the panel never writing.
    #[test]
    fn a_file_it_reads_is_written_whole() {
        let _language = crate::i18n::language_lock();
        let folder = Scratch::new("written");
        let mut pane = ReviewPane::default();
        pane.folder = Some(folder.0.to_string_lossy().into_owned());
        pane.read(&folder.0);
        assert!(pane.unread.is_none());
        assert!(pane.message.is_empty());
        pane.review
            .add(
                Draft {
                    at: 2.0,
                    problem: "口型对不上".to_owned(),
                    ..Draft::default()
                },
                Stamp::unix(1_800_000_000),
            )
            .expect("a note with words in it");
        pane.store().expect("a file it read is written whole");
        let text = std::fs::read_to_string(folder.0.join(review::FILE)).expect("the file");
        assert_eq!(text, pane.review.to_text());
    }
}
