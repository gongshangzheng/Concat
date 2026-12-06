// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Every bundled template's layout is the one this crate declares, its
//! document is the one the generator writes, and its files pass the checks
//! a seed runs - with each fault those checks refuse shown to refuse.

use std::path::PathBuf;

use concat_doc::Document;
use concat_doc::model::{Content, Model};
use vedit_templates::check::{self, BundleFile};
use vedit_templates::layout::{self, FONT_FAMILY, HEIGHT, RATE, WIDTH};

fn templates() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("..")
        .join("assets")
        .join("templates")
}

fn manifest(layout: &layout::Layout) -> serde_json::Value {
    serde_json::json!({
        "name": layout.name,
        "width": WIDTH,
        "height": HEIGHT,
        "rateNum": RATE.num(),
        "rateDen": RATE.den(),
    })
}

/// A layout's bundle, its document and manifest replaced by `document`.
fn files_with(layout: &layout::Layout, document: &Document<Model>) -> Vec<(String, Vec<u8>)> {
    let folder = templates().join(layout.folder);
    let mut owned: Vec<(String, Vec<u8>)> = check::of_dir(&folder).expect("the bundle reads");
    owned.retain(|(path, _)| path != "template.concat" && path != "template.json");
    owned.push((
        "template.concat".to_owned(),
        concat_doc::file::write(document).into_bytes(),
    ));
    owned.push((
        "template.json".to_owned(),
        serde_json::to_vec_pretty(&manifest(layout)).expect("encodes"),
    ));
    owned.sort();
    owned
}

fn check_owned(owned: &[(String, Vec<u8>)]) -> Result<check::Checked, String> {
    let files: Vec<BundleFile<'_>> = owned
        .iter()
        .map(|(path, bytes)| BundleFile { path, bytes })
        .collect();
    check::check(&files)
}

/// The document with one title edited, and its bundle around it.
fn with_title(
    layout: &layout::Layout,
    edit: impl FnOnce(&mut concat_doc::model::Title),
) -> Vec<(String, Vec<u8>)> {
    let document = layout::document(layout);
    let id = document
        .items
        .iter()
        .find(|(_, item)| matches!(item.content, Content::Title(_)))
        .map(|(id, _)| id)
        .expect("a title");
    let mut draft = document.begin("Edit a title", concat_doc::Origin(0));
    draft
        .items
        .update(id, |item| {
            let Content::Title(title) = &mut item.content else {
                unreachable!("a title")
            };
            edit(title);
        })
        .expect("edits");
    let document = draft.commit().expect("commits").into_document();
    files_with(layout, &document)
}

#[test]
fn every_bundled_template_declares_its_layout() {
    let mut declared: Vec<&str> = layout::LAYOUTS.iter().map(|layout| layout.folder).collect();
    declared.sort();
    let mut bundled = vedit_templates::bundled_names();
    bundled.sort();
    assert_eq!(declared, bundled);
}

#[test]
fn every_bundled_template_carries_the_files_its_layout_names() {
    for layout in layout::LAYOUTS {
        let folder = templates().join(layout.folder);
        assert!(
            folder.join(layout::FONT_PATH).is_file(),
            "{} carries its face",
            layout.folder
        );
        assert!(
            folder.join(layout::BACKGROUND_PATH).is_file(),
            "{} carries its background",
            layout.folder
        );
        assert!(
            folder.join("poster.jpg").is_file(),
            "{} carries a poster",
            layout.folder
        );
    }
}

#[test]
fn every_checked_in_document_matches_the_layout_it_declares() {
    for layout in layout::LAYOUTS {
        let folder = templates().join(layout.folder);
        let checked_in = std::fs::read_to_string(folder.join("template.concat"))
            .expect("the checked-in document");
        assert_eq!(
            checked_in,
            concat_doc::file::write(&layout::document(layout)),
            "{} was generated from a layout that has since changed: run \
             `cargo run -p vedit-templates --example make_templates` from src/",
            layout.folder
        );
        let written: serde_json::Value = serde_json::from_slice(
            &std::fs::read(folder.join("template.json")).expect("the checked-in manifest"),
        )
        .expect("the manifest is JSON");
        assert_eq!(written, manifest(layout), "{}", layout.folder);
    }
}

#[test]
fn every_bundled_template_passes_the_checks_a_seed_runs() {
    for layout in layout::LAYOUTS {
        let checked = check::verify_dir(&templates().join(layout.folder))
            .unwrap_or_else(|error| panic!("{}: {error}", layout.folder));
        assert_eq!(checked.families, vec![FONT_FAMILY.to_owned()]);
        assert_eq!(checked.licences.len(), 1, "{}", layout.folder);
        assert_eq!(checked.titles, layout.lines.len(), "{}", layout.folder);
        assert!(checked.characters > 0);
    }
}

#[test]
fn a_bundle_that_lost_its_face_is_refused_by_family_and_path() {
    let layout = &layout::LAYOUTS[1];
    let mut owned = check::of_dir(&templates().join(layout.folder)).expect("reads");
    owned.retain(|(path, _)| path != layout::FONT_PATH);
    let error = check_owned(&owned).expect_err("a bundle without its face is refused");
    assert!(error.contains(FONT_FAMILY), "{error}");
    assert!(error.contains("NotoSansCJKsc-Concat.otf"), "{error}");
}

#[test]
fn a_bundle_that_lost_its_own_picture_is_refused() {
    let layout = &layout::LAYOUTS[2];
    let mut owned = check::of_dir(&templates().join(layout.folder)).expect("reads");
    owned.retain(|(path, _)| path != layout::BACKGROUND_PATH);
    let error = check_owned(&owned).expect_err("a bundle without its picture is refused");
    assert!(error.contains("is missing"), "{error}");
    assert!(error.contains("background.mp4"), "{error}");
}

#[test]
fn a_bundle_that_lost_its_licence_is_refused() {
    let layout = &layout::LAYOUTS[1];
    let mut owned = check::of_dir(&templates().join(layout.folder)).expect("reads");
    owned.retain(|(path, _)| !path.starts_with("assets/LICENSE"));
    let error = check_owned(&owned).expect_err("a face without its licence is refused");
    assert!(error.contains("without its licence"), "{error}");
    assert!(error.contains("NotoSansCJKsc-Concat.otf"), "{error}");
}

#[test]
fn a_licence_that_names_another_face_is_not_this_face_s_licence() {
    let layout = &layout::LAYOUTS[1];
    let mut owned = check::of_dir(&templates().join(layout.folder)).expect("reads");
    for (path, _) in &mut owned {
        if path.starts_with("assets/LICENSE") {
            *path = path.replace("LICENSE-NotoSansCJK", "LICENSE-HankenGrotesk");
        }
    }
    let error = check_owned(&owned).expect_err("the licence is not this face's");
    assert!(error.contains("without its licence"), "{error}");
}

#[test]
fn a_title_in_a_family_the_bundle_does_not_declare_is_refused() {
    let layout = &layout::LAYOUTS[0];
    let owned = with_title(layout, |title| {
        title.font_family = "Hanken Grotesk".to_owned()
    });
    let error = check_owned(&owned).expect_err("an undeclared family is refused");
    assert!(error.contains("Hanken Grotesk"), "{error}");
    assert!(error.contains("does not declare"), "{error}");
}

#[test]
fn a_character_the_face_lacks_is_refused_by_character() {
    // The bundled face is a Chinese subset with no Latin digits, which is
    // exactly the fault a person would see as a box in the title.
    let layout = &layout::LAYOUTS[0];
    let owned = with_title(layout, |title| title.content = "第 1 步".to_owned());
    let error = check_owned(&owned).expect_err("a missing glyph is refused");
    assert!(error.contains("no glyph for '1'"), "{error}");
    assert!(error.contains(FONT_FAMILY), "{error}");
}

#[test]
fn a_title_outside_the_frame_is_refused() {
    let layout = &layout::LAYOUTS[0];
    let document = layout::document(layout);
    let id = document
        .items
        .iter()
        .find(|(_, item)| matches!(item.content, Content::Title(_)))
        .map(|(id, _)| id)
        .expect("a title");
    let mut draft = document.begin("Move a title off the frame", concat_doc::Origin(0));
    draft
        .items
        .update(id, |item| item.picture.offset_y.value = 0.9)
        .expect("moves");
    let document = draft.commit().expect("commits").into_document();
    let owned = files_with(layout, &document);
    let error = check_owned(&owned).expect_err("a title off the frame is refused");
    assert!(error.contains("sits at"), "{error}");
}

#[test]
fn a_bundle_whose_document_is_not_a_document_is_refused() {
    let layout = &layout::LAYOUTS[0];
    let mut owned = check::of_dir(&templates().join(layout.folder)).expect("reads");
    for (path, bytes) in &mut owned {
        if path == "template.concat" {
            *bytes = b"{\"not\":\"a document\"}".to_vec();
        }
    }
    let error = check_owned(&owned).expect_err("a bad document is refused");
    assert!(error.contains("not a document"), "{error}");
}

#[test]
fn a_bundle_without_a_document_is_refused() {
    let layout = &layout::LAYOUTS[0];
    let mut owned = check::of_dir(&templates().join(layout.folder)).expect("reads");
    owned.retain(|(path, _)| path != "template.concat");
    let error = check_owned(&owned).expect_err("a bundle with no document is refused");
    assert!(error.contains("no template.concat"), "{error}");
}

/// The seed itself refuses a bundle that fails the checks, naming it: the
/// checked-in set passes, which the test above shows file by file.
#[test]
fn seeding_the_bundled_set_reports_what_it_copied() {
    let scratch = tempfile::tempdir().expect("scratch");
    let report = vedit_templates::seed(scratch.path()).expect("the bundled set seeds");
    assert_eq!(report.seeded, vedit_templates::bundled_names());
    for layout in layout::LAYOUTS {
        let folder = scratch.path().join("templates").join(layout.folder);
        assert_eq!(
            std::fs::read(folder.join("assets").join("LICENSE-NotoSansCJK.txt")).ok(),
            std::fs::read(
                templates()
                    .join(layout.folder)
                    .join("assets/LICENSE-NotoSansCJK.txt")
            )
            .ok(),
            "{} ships its licence",
            layout.folder
        );
    }
}
