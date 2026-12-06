// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! `review.notes` through the API: the review notes as a sidecar in the
//! project's folder, written and read back through the same door.
//!
//! The proofs this file is for are the ones a person would ask for. A note
//! written today is a note somebody else's session reads tomorrow: a **new
//! `Api`**, opened on the same folder, sees the same ids at the same times -
//! which is what "it survives closing the project" means. A note about a file
//! whose material has gone says so: the reply names the note and the media,
//! not a count. And the folder can be called anything at all, spaces and
//! Chinese characters included, because the sidecar is found from the project
//! path the caller gave and never from a path of this build's own.

use std::path::{Path, PathBuf};

use super::*;
use crate::message::{
    Reply, Request, Response, ReviewMediaInput, ReviewNoteDraft, ReviewNotePatch, ReviewReport,
};

/// An API with its own scratch config and data folders, and a sink that drops
/// events.
fn scratch_api() -> (Api, tempfile::TempDir) {
    let scratch = tempfile::tempdir().expect("scratch");
    (reopened(&scratch), scratch)
}

/// Another API on the same folders: what a second session on the same project
/// sees, with nothing of the first one's memory in it.
fn reopened(scratch: &tempfile::TempDir) -> Api {
    let dirs = AppDirs {
        config: scratch.path().join("config"),
        data: scratch.path().join("data"),
    };
    Api::with_dirs(dirs, Arc::new(|_event: Event| {}))
}

/// The session that wrote the notes, closed, and then another one opened on
/// the same folders. A project folder is held by one session at a time - the
/// claim's lock file names the process - so the writing session has to be
/// gone for this to be the "close it and come back" these tests are about.
fn after_closing(api: Api, scratch: &tempfile::TempDir) -> Api {
    drop(api);
    reopened(scratch)
}

fn answered(response: Response) -> Reply {
    match response {
        Response::Result(reply) => reply,
        Response::Error(error) => panic!("refused: {error:?}"),
    }
}

fn error_of(response: Response) -> ApiError {
    match response {
        Response::Result(reply) => panic!(
            "answered: {}",
            serde_json::to_string(&reply).unwrap_or_else(|_| "(unprintable)".to_owned())
        ),
        Response::Error(error) => error,
    }
}

fn report_of(reply: Reply) -> ReviewReport {
    match reply {
        Reply::Review(report) => report,
        other => panic!(
            "not a review report: {}",
            serde_json::to_string(&other).unwrap_or_else(|_| "(unprintable)".to_owned())
        ),
    }
}

fn secs(s: f64) -> concat_doc::Tick {
    concat_doc::Tick::from_display_seconds(s).expect("a place")
}

fn length(s: f64) -> concat_doc::TickLen {
    concat_doc::TickLen::try_from(secs(s).get()).expect("a length")
}

/// A note as a caller writes one.
fn draft(at: f64, problem: &str) -> ReviewNoteDraft {
    ReviewNoteDraft {
        at,
        problem: problem.to_owned(),
        screenshot: None,
        media: None,
    }
}

fn list(path: &str) -> Request {
    Request::ReviewNotes {
        path: path.to_owned(),
        op: "list".to_owned(),
        note: None,
        id: None,
        patch: None,
    }
}

fn add(path: &str, note: ReviewNoteDraft) -> Request {
    Request::ReviewNotes {
        path: path.to_owned(),
        op: "add".to_owned(),
        note: Some(note),
        id: None,
        patch: None,
    }
}

fn update(path: &str, id: &str, patch: ReviewNotePatch) -> Request {
    Request::ReviewNotes {
        path: path.to_owned(),
        op: "update".to_owned(),
        note: None,
        id: Some(id.to_owned()),
        patch: Some(patch),
    }
}

fn status(path: &str, id: &str, op: &str) -> Request {
    Request::ReviewNotes {
        path: path.to_owned(),
        op: op.to_owned(),
        note: None,
        id: Some(id.to_owned()),
        patch: None,
    }
}

/// A project with two files in its bin: one inside the project's folder, so a
/// note about it records a path from that folder, and one outside it.
struct Cut {
    path: String,
    inside: dm::MediaId,
    outside: dm::MediaId,
    inside_file: PathBuf,
    outside_file: PathBuf,
}

fn project(api: &mut Api, location: &Path, name: &str) -> Cut {
    std::fs::create_dir_all(location).expect("the folder the project goes in");
    answered(api.dispatch(Request::ProjectCreate {
        location: location.to_string_lossy().into_owned(),
        name: name.to_owned(),
        video: None,
    }));
    let path = location.join(name).to_string_lossy().into_owned();
    // One file inside the project's folder and one beside it: the two cases a
    // note's recorded path has to survive.
    let inside_file = Path::new(&path).join("media").join("口播 素材.mp4");
    std::fs::create_dir_all(inside_file.parent().expect("a folder")).expect("media folder");
    std::fs::write(&inside_file, b"....ftypisom....").expect("a file");
    let outside_file = location.join("探班 片段.mp4");
    std::fs::write(&outside_file, b"....ftypisom....").expect("a file");

    let session = api.sessions.get_mut(&key_of(&path)).expect("the project");
    let mut place = |file: &Path, name: &str| -> dm::MediaId {
        session
            .apply(&DocCommand::AddMedia {
                media: dm::Media {
                    path: file.to_string_lossy().into_owned(),
                    name: name.to_owned(),
                    kind: dm::MediaKind::Video,
                    length: Some(length(20.0)),
                    has_sound: true,
                    ..dm::Media::default()
                },
            })
            .expect("a file in the bin")
            .applied
            .created
            .expect("a file")
            .typed()
            .expect("a file's id")
    };
    let inside = place(&inside_file, "口播 素材.mp4");
    let outside = place(&outside_file, "探班 片段.mp4");
    Cut {
        path,
        inside,
        outside,
        inside_file,
        outside_file,
    }
}

/// The sidecar's path, which is what the API writes and nothing else does.
fn sidecar(path: &str) -> PathBuf {
    Path::new(path).join(vedit_editorial::review::FILE)
}

fn text_of(path: &str) -> String {
    std::fs::read_to_string(sidecar(path)).expect("the review file")
}

fn note(report: &ReviewReport, id: &str) -> crate::message::ReviewNoteInfo {
    report
        .notes
        .iter()
        .find(|note| note.id == id)
        .unwrap_or_else(|| panic!("no {id}: {:?}", report.notes))
        .clone()
}

#[test]
fn three_notes_are_there_with_the_same_ids_and_times_after_the_project_is_opened_again() {
    let (mut api, scratch) = scratch_api();
    let cut = project(&mut api, scratch.path(), "cut");

    let mut third = draft(30.0, "结尾太急");
    third.screenshot = Some("review/n3.png".to_owned());
    third.media = Some(ReviewMediaInput {
        id: cut.inside.to_string(),
        path: None,
    });
    for (note, id) in [
        (add(&cut.path, draft(12.5, "字挡住了脸")), "n1"),
        (add(&cut.path, draft(4.0, "有回声")), "n2"),
        (add(&cut.path, third), "n3"),
    ] {
        let report = report_of(answered(api.dispatch(note)));
        assert_eq!(report.changed_id.as_deref(), Some(id), "{report:?}");
    }
    // The reply is the whole file, by where the notes are on the timeline.
    let written = report_of(answered(api.dispatch(list(&cut.path))));
    assert_eq!(
        written
            .notes
            .iter()
            .map(|note| (note.id.as_str(), note.at))
            .collect::<Vec<_>>(),
        [("n2", 4.0), ("n1", 12.5), ("n3", 30.0)],
        "{written:?}"
    );
    assert_eq!(written.changed_id, None, "a list changes nothing");
    assert!(written.missing.is_empty());
    // The file inside the project is named from the project; the one beside
    // it keeps the path the bin holds.
    let with_media = note(&written, "n3").media.expect("a media");
    assert_eq!(with_media.id, cut.inside.to_string());
    assert!(
        Path::new(&with_media.path).is_relative(),
        "{:?} is named from the project's folder",
        with_media.path
    );
    assert_eq!(
        note(&written, "n3").screenshot.as_deref(),
        Some("review/n3.png")
    );
    assert_eq!(note(&written, "n3").status, "open");
    assert_eq!(note(&written, "n1").created, note(&written, "n1").updated);
    // Saved, so the second session's bin holds the file n3 points at: the
    // notes are a sidecar, but the media ids in them are the document's.
    answered(api.dispatch(Request::ProjectSave {
        path: cut.path.clone(),
        name: None,
    }));

    // Another session, opened on the same folder, sees the same three notes.
    let mut second = after_closing(api, &scratch);
    answered(second.dispatch(Request::ProjectOpen {
        path: cut.path.clone(),
    }));
    let read = report_of(answered(second.dispatch(list(&cut.path))));
    assert_eq!(
        read.notes
            .iter()
            .map(|note| (note.id.as_str(), note.at))
            .collect::<Vec<_>>(),
        [("n2", 4.0), ("n1", 12.5), ("n3", 30.0)],
        "the ids and the times survive the session that wrote them"
    );
    assert_eq!(note(&read, "n1").problem, "字挡住了脸");
    assert!(
        read.missing.is_empty(),
        "the bin came back with the project: {:?}",
        read.missing
    );

    // Changed in the second session: an edit and a status. A stamp is whole
    // seconds, so the wait is what makes "when it changed" a different second
    // from "when it was written" rather than the same one.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let changed = report_of(answered(second.dispatch(update(
        &cut.path,
        "n1",
        ReviewNotePatch {
            problem: Some("字挡住了半张脸".to_owned()),
            ..ReviewNotePatch::default()
        },
    ))));
    assert_eq!(changed.changed_id.as_deref(), Some("n1"));
    assert_eq!(note(&changed, "n1").problem, "字挡住了半张脸");
    assert_eq!(
        note(&changed, "n1").at,
        12.5,
        "a problem is corrected without the note moving"
    );
    let done = report_of(answered(second.dispatch(status(&cut.path, "n2", "done"))));
    assert_eq!(note(&done, "n2").status, "done");

    // And a third session sees both changes, with the stamps that say when.
    let mut third = after_closing(second, &scratch);
    answered(third.dispatch(Request::ProjectOpen {
        path: cut.path.clone(),
    }));
    let last = report_of(answered(third.dispatch(list(&cut.path))));
    assert_eq!(note(&last, "n1").problem, "字挡住了半张脸");
    assert_eq!(note(&last, "n2").status, "done");
    assert_eq!(note(&last, "n3").status, "open");
    assert_ne!(
        note(&last, "n2").updated,
        note(&last, "n2").created,
        "a note that changed says when"
    );
    assert!(text_of(&cut.path).contains("concat-review"), "the sidecar");
}

#[test]
fn the_sidecar_is_not_the_project_and_neither_a_save_nor_an_undo_touches_it() {
    let (mut api, scratch) = scratch_api();
    let cut = project(&mut api, scratch.path(), "cut");
    answered(api.dispatch(add(&cut.path, draft(3.0, "开头的字太小"))));
    answered(api.dispatch(add(&cut.path, draft(9.0, "背景音乐太响"))));

    // Saving the project writes `project.concat`, and the notes are not in it.
    answered(api.dispatch(Request::ProjectSave {
        path: cut.path.clone(),
        name: None,
    }));
    let document = std::fs::read_to_string(Path::new(&cut.path).join("project.concat"))
        .expect("the document a save wrote");
    assert!(!document.contains("开头的字太小"), "{document}");
    assert!(!document.contains("concat-review"), "{document}");
    // Nor does the document the API hands back.
    let handed = answered(api.dispatch(Request::ProjectDocument {
        path: cut.path.clone(),
    }));
    let text = serde_json::to_string(&handed).expect("the document as JSON");
    assert!(!text.contains("concat-review"), "{text}");
    assert!(!text.contains("开头的字太小"), "{text}");
    assert!(
        sidecar(&cut.path).is_file(),
        "and the sidecar is its own file"
    );

    // An edit and its undo: the notes are not part of the history.
    answered(api.dispatch(Request::EditApply {
        path: cut.path.clone(),
        command: Box::new(Command::AddTrack { bottom: false }),
    }));
    answered(api.dispatch(Request::EditUndo {
        path: cut.path.clone(),
    }));
    let after = report_of(answered(api.dispatch(list(&cut.path))));
    assert_eq!(after.notes.len(), 2, "{after:?}");
    assert_eq!(note(&after, "n2").problem, "背景音乐太响");
}

#[test]
fn the_material_a_note_points_at_is_named_when_it_goes() {
    let (mut api, scratch) = scratch_api();
    let cut = project(&mut api, scratch.path(), "cut");
    let mut inside = draft(2.0, "这一句要重录");
    inside.media = Some(ReviewMediaInput {
        id: cut.inside.to_string(),
        path: None,
    });
    let mut outside = draft(6.0, "这段画面要换");
    outside.media = Some(ReviewMediaInput {
        id: cut.outside.to_string(),
        path: None,
    });
    answered(api.dispatch(add(&cut.path, inside)));
    answered(api.dispatch(add(&cut.path, outside)));
    let fine = report_of(answered(api.dispatch(list(&cut.path))));
    assert!(fine.missing.is_empty(), "{:?}", fine.missing);

    // The file beside the project is moved away.
    std::fs::rename(&cut.outside_file, cut.outside_file.with_extension("moved"))
        .expect("the file moved");
    let one = report_of(answered(api.dispatch(list(&cut.path))));
    assert_eq!(one.missing.len(), 1, "{:?}", one.missing);
    assert_eq!(one.missing[0].id, "n2");
    assert_eq!(one.missing[0].media, cut.outside.to_string());
    assert_eq!(one.missing[0].why, "fileGone");
    assert_eq!(
        one.missing[0].path,
        cut.outside_file.to_string_lossy().into_owned(),
        "the path the note recorded"
    );
    let said = &one.missing[0].message;
    assert!(
        said.contains("note n2") && said.contains(&cut.outside.to_string()),
        "{said}"
    );
    assert!(one.message.contains(said), "and the reply says it too");

    // And the file the project holds is taken out of the bin.
    {
        let session = api
            .sessions
            .get_mut(&key_of(&cut.path))
            .expect("the project");
        session
            .apply(&DocCommand::RemoveMedia { media: cut.inside })
            .expect("the file out of the bin");
    }
    let both = report_of(answered(api.dispatch(list(&cut.path))));
    assert_eq!(both.missing.len(), 2, "{:?}", both.missing);
    let gone = both
        .missing
        .iter()
        .find(|missing| missing.id == "n1")
        .expect("the note about the file that left the bin");
    assert_eq!(gone.media, cut.inside.to_string());
    assert_eq!(gone.why, "notInBin");
    assert!(
        Path::new(&gone.path).is_relative(),
        "the note recorded a path from the project: {:?}",
        gone.path
    );
    assert!(
        gone.message.contains("note n1") && gone.message.contains("media bin"),
        "{}",
        gone.message
    );
}

#[test]
fn a_folder_with_spaces_and_chinese_characters_carries_its_notes() {
    let (mut api, scratch) = scratch_api();
    // A real path with a space in every part and a Chinese one too, which is
    // what a person on this machine actually makes.
    let location = scratch.path().join("审 片 反 馈");
    let cut = project(&mut api, &location, "第 一 版");
    assert!(cut.path.contains("审 片 反 馈") && cut.path.contains("第 一 版"));

    for (at, problem) in [(1.0, "第一处：字幕错字"), (7.5, "第二处：音乐太响")] {
        report_of(answered(api.dispatch(add(&cut.path, draft(at, problem)))));
    }
    let mut with_media = draft(15.0, "第三处：口播 素材 的画面要换");
    with_media.media = Some(ReviewMediaInput {
        id: cut.inside.to_string(),
        path: None,
    });
    answered(api.dispatch(add(&cut.path, with_media)));
    // Saved, so the second session's bin holds the file n3 points at.
    answered(api.dispatch(Request::ProjectSave {
        path: cut.path.clone(),
        name: None,
    }));

    let mut second = after_closing(api, &scratch);
    answered(second.dispatch(Request::ProjectOpen {
        path: cut.path.clone(),
    }));
    let read = report_of(answered(second.dispatch(list(&cut.path))));
    assert_eq!(read.notes.len(), 3, "{read:?}");
    assert_eq!(
        read.notes
            .iter()
            .map(|note| (note.id.as_str(), note.at))
            .collect::<Vec<_>>(),
        [("n1", 1.0), ("n2", 7.5), ("n3", 15.0)]
    );
    assert_eq!(note(&read, "n3").problem, "第三处：口播 素材 的画面要换");
    let media = note(&read, "n3").media.expect("a media");
    assert_eq!(
        media.path,
        format!("media{}口播 素材.mp4", std::path::MAIN_SEPARATOR)
    );
    assert!(read.missing.is_empty(), "{:?}", read.missing);

    // Corrected and marked done in the second session, and seen in the third.
    answered(second.dispatch(update(
        &cut.path,
        "n2",
        ReviewNotePatch {
            problem: Some("第二处：音乐 太响".to_owned()),
            ..ReviewNotePatch::default()
        },
    )));
    answered(second.dispatch(status(&cut.path, "n1", "done")));
    let mut third = after_closing(second, &scratch);
    answered(third.dispatch(Request::ProjectOpen {
        path: cut.path.clone(),
    }));
    let last = report_of(answered(third.dispatch(list(&cut.path))));
    assert_eq!(note(&last, "n2").problem, "第二处：音乐 太响");
    assert_eq!(note(&last, "n1").status, "done");
    // Back open again, which is what a note marked too early needs.
    let reopened_note = report_of(answered(third.dispatch(status(&cut.path, "n1", "reopen"))));
    assert_eq!(note(&reopened_note, "n1").status, "open");
}

#[test]
fn an_op_the_api_does_not_have_or_a_field_it_needs_is_refused_by_name() {
    let (mut api, scratch) = scratch_api();
    let cut = project(&mut api, scratch.path(), "cut");
    answered(api.dispatch(add(&cut.path, draft(1.0, "原有的问题"))));

    let mut wrong_op = list(&cut.path);
    if let Request::ReviewNotes { op, .. } = &mut wrong_op {
        *op = "delete".to_owned();
    }
    let said = error_of(api.dispatch(wrong_op)).message;
    assert!(said.contains("delete"), "{said}");
    assert!(
        said.contains("add") && said.contains("list") && said.contains("update"),
        "{said}"
    );

    let said = error_of(api.dispatch(Request::ReviewNotes {
        path: cut.path.clone(),
        op: "add".to_owned(),
        note: None,
        id: None,
        patch: None,
    }))
    .message;
    assert!(said.contains("note"), "{said}");

    let said = error_of(api.dispatch(Request::ReviewNotes {
        path: cut.path.clone(),
        op: "update".to_owned(),
        note: None,
        id: None,
        patch: Some(ReviewNotePatch::default()),
    }))
    .message;
    assert!(said.contains("id"), "{said}");

    let said = error_of(api.dispatch(Request::ReviewNotes {
        path: cut.path.clone(),
        op: "update".to_owned(),
        note: None,
        id: Some("n1".to_owned()),
        patch: None,
    }))
    .message;
    assert!(said.contains("patch"), "{said}");

    let said = error_of(api.dispatch(status(&cut.path, "n9", "done"))).message;
    assert!(said.contains("n9"), "{said}");

    let said = error_of(api.dispatch(add(&cut.path, draft(2.0, "   ")))).message;
    assert!(
        said.contains("note n2") && said.contains("problem"),
        "{said}"
    );

    let mut absolute = draft(2.0, "截图在别处");
    absolute.screenshot = Some("D:\\cut\\shot.png".to_owned());
    let said = error_of(api.dispatch(add(&cut.path, absolute))).message;
    assert!(
        said.contains("note n2") && said.contains("absolute"),
        "{said}"
    );

    let mut nowhere = draft(2.0, "不存在的素材");
    nowhere.media = Some(ReviewMediaInput {
        id: "m99".to_owned(),
        path: None,
    });
    let said = error_of(api.dispatch(add(&cut.path, nowhere))).message;
    assert!(said.contains("m99"), "{said}");

    let said = error_of(api.dispatch(update(
        &cut.path,
        "n1",
        ReviewNotePatch {
            status: Some("maybe".to_owned()),
            ..ReviewNotePatch::default()
        },
    )))
    .message;
    assert!(said.contains("maybe") && said.contains("open"), "{said}");

    // Nothing any of that refused changed anything: still one note, still the
    // problem it had, and the id the next one is minted from is still n2.
    let after = report_of(answered(api.dispatch(list(&cut.path))));
    assert_eq!(after.notes.len(), 1, "{after:?}");
    assert_eq!(note(&after, "n1").problem, "原有的问题");
    let added = report_of(answered(
        api.dispatch(add(&cut.path, draft(3.0, "新的一条"))),
    ));
    assert_eq!(added.changed_id.as_deref(), Some("n2"));
}

#[test]
fn a_folder_that_is_not_a_project_and_a_file_that_is_not_a_review_are_both_named() {
    let (mut api, scratch) = scratch_api();
    let cut = project(&mut api, scratch.path(), "cut");

    // A folder that is not there, and a path that is a file.
    let missing = scratch
        .path()
        .join("not 这里")
        .to_string_lossy()
        .into_owned();
    let said = error_of(api.dispatch(list(&missing))).message;
    assert!(said.contains("not there"), "{said}");
    let file = cut.inside_file.to_string_lossy().into_owned();
    let said = error_of(api.dispatch(list(&file))).message;
    assert!(said.contains("file"), "{said}");

    // A sidecar somebody edited into nonsense: the refusal names the file and
    // where the trouble is.
    std::fs::write(sidecar(&cut.path), "{\"concat-review\": 1, \"notes\": [}").expect("a bad file");
    let said = error_of(api.dispatch(list(&cut.path))).message;
    assert!(said.contains("review.json"), "{said}");
    assert!(said.contains("JSON"), "{said}");

    // A list on a project with no sidecar writes nothing.
    let fresh = project(&mut api, scratch.path(), "fresh");
    assert!(!sidecar(&fresh.path).exists());
    let empty = report_of(answered(api.dispatch(list(&fresh.path))));
    assert!(empty.notes.is_empty());
    assert!(empty.message.contains("0 note"), "{}", empty.message);
    assert!(
        !sidecar(&fresh.path).exists(),
        "asking what the notes are does not make a file"
    );
}
