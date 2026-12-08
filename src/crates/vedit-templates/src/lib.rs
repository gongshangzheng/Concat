// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Concat's bundled explainer templates, seeded into a person's library.
//!
//! A template is ordinary data upstream already reads from
//! `<config>/templates/<name>/`: `template.json`, `template.concat`, the
//! `assets/` the bundle carries, and `poster.jpg`. The ones here ship inside
//! the binary (see `build.rs`) and are copied out once, on the first launch
//! that finds no seed marker. A folder the person already has is left alone,
//! so an edited template is never overwritten by an update.
//!
//! Seeding writes each template to a staging folder and renames it into
//! place. A failure halfway leaves no half-template in the gallery; the next
//! launch tries again.
//!
//! What a bundle must hold before it seeds is in [`check`]: its own face, a
//! licence for that face, and titles whose characters the face draws. The
//! typography shipped in each bundle is declared in [`layout`], and the
//! checked-in documents are held to that declaration by this crate's tests.

use std::path::{Path, PathBuf};

pub mod check;
pub mod layout;
mod sfnt;

/// One file of a bundled template.
pub struct BundledFile {
    /// The template folder's name under `assets/templates/`.
    pub template: &'static str,
    /// The file's path inside that folder, with `/` separators.
    pub path: &'static str,
    /// The file's bytes.
    pub bytes: &'static [u8],
}

include!(concat!(env!("OUT_DIR"), "/bundled_templates.rs"));

/// The marker inside `<config>/templates/` saying the bundled set was seeded.
///
/// It lives inside the library, not beside it, so deleting the whole library
/// also resets the seed and the next launch puts the templates back. Deleting
/// one template keeps the marker and keeps the deletion.
pub const MARKER: &str = ".bundled-templates-v1";

/// What a seed did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeedReport {
    /// Templates copied into an empty library.
    pub seeded: Vec<String>,
    /// Templates whose folder already existed, and was left as it was.
    pub kept: Vec<String>,
}

/// Copies the bundled templates into `config/templates/`, once.
///
/// A missing marker means this library has never been seeded. Templates whose
/// folder already exists are kept rather than overwritten. The marker is
/// written only after every template is in place, so a failed seed is tried
/// again next launch. An already-seeded library does nothing and touches no
/// files.
pub fn seed(config: &Path) -> Result<SeedReport, String> {
    let library = config.join("templates");
    let marker = library.join(MARKER);
    let mut report = SeedReport::default();
    if marker.is_file() {
        return Ok(report);
    }
    std::fs::create_dir_all(&library)
        .map_err(|error| format!("could not create {}: {error}", library.display()))?;

    for template in names() {
        // A bundle that would seed into something unusable is refused here,
        // naming the template, rather than opening a person's project on a
        // face their machine does not have.
        let files = bundle_files(template);
        check::check(&files)
            .map_err(|error| format!("the bundled template {template:?} cannot ship: {error}"))?;
        let destination = library.join(template);
        if destination.exists() {
            report.kept.push(template.to_owned());
            continue;
        }
        let staging = library.join(format!(".{template}.seeding"));
        let _ = std::fs::remove_dir_all(&staging);
        if let Err(error) =
            write_template(&staging, template).and_then(|()| rename(&staging, &destination))
        {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(error);
        }
        report.seeded.push(template.to_owned());
    }

    std::fs::write(&marker, b"v1\n")
        .map_err(|error| format!("could not write {}: {error}", marker.display()))?;
    Ok(report)
}

/// One template's files, for the check above.
fn bundle_files(template: &str) -> Vec<check::BundleFile<'_>> {
    BUNDLED
        .iter()
        .filter(|file| file.template == template)
        .map(|file| check::BundleFile {
            path: file.path,
            bytes: file.bytes,
        })
        .collect()
}

/// The template folders in the order `build.rs` sorted them.
fn names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for file in BUNDLED {
        if !names.contains(&file.template) {
            names.push(file.template);
        }
    }
    names
}

/// Writes every file of `template` under `folder`, making its directories.
fn write_template(folder: &Path, template: &str) -> Result<(), String> {
    for file in BUNDLED.iter().filter(|file| file.template == template) {
        let path = folder.join(file.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        std::fs::write(&path, file.bytes)
            .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    }
    Ok(())
}

/// Renames a finished staging folder into the library.
///
/// A destination that appeared while the template was being written is kept:
/// another process seeded first, and both seeds agree on the bytes.
fn rename(staging: &Path, destination: &Path) -> Result<(), String> {
    match std::fs::rename(staging, destination) {
        Ok(()) => Ok(()),
        Err(error) if destination.exists() => {
            let _ = std::fs::remove_dir_all(staging);
            let _ = error;
            Ok(())
        }
        Err(error) => Err(format!(
            "could not move {} to {}: {error}",
            staging.display(),
            destination.display()
        )),
    }
}

/// The bundled templates' folder names, for a test or a status line.
pub fn bundled_names() -> Vec<&'static str> {
    names()
}

/// The bytes of one bundled file, or None when no template holds that path.
pub fn bundled_file(template: &str, path: &str) -> Option<&'static [u8]> {
    BUNDLED
        .iter()
        .find(|file| file.template == template && file.path == path)
        .map(|file| file.bytes)
}

/// A template folder under `library` for a name, for a caller that would
/// otherwise spell the path itself.
pub fn template_dir(library: &Path, name: &str) -> PathBuf {
    library.join(name)
}

/// Fails when a font a template carries under `assets/` is not in the bundle,
/// naming the family a person chose.
///
/// A font outside `assets/` is not checked here: it is not part of the
/// bundle, and the packer refuses to make one that names a file it did not
/// copy. A font name under `assets/` that climbs back out of it -
/// `assets/../../etc/passwd` - is refused by its name alone, before there is
/// any file to look at, so a template cannot read the host's files through
/// this check (audit #8). Returns the first missing face so an instantiation
/// can stop before it makes a project folder.
pub fn check_bundled_fonts(bundle: &Path, fonts: &[concat_doc::model::Font]) -> Result<(), String> {
    let assets = bundle.join("assets");
    for font in fonts {
        let Some(relative) = font.path.strip_prefix("assets/") else {
            continue;
        };
        if !is_beneath(relative) {
            return Err(format!(
                "the template's font {:?} does not stay inside the template's assets: {:?}",
                font.family, font.path
            ));
        }
        let file = assets.join(relative);
        if !file.is_file() {
            return Err(format!(
                "the template's font {:?} is missing: {}",
                font.family,
                file.display()
            ));
        }
        // A link under `assets/` that points out of it is the same escape
        // by another route, and only the resolved path shows it.
        if let (Ok(real), Ok(root)) = (file.canonicalize(), assets.canonicalize())
            && !real.starts_with(&root)
        {
            return Err(format!(
                "the template's font {:?} does not stay inside the template's assets: {:?}",
                font.family, font.path
            ));
        }
    }
    Ok(())
}

/// Whether `relative` names a file inside the folder it is joined to:
/// every part of it is an ordinary name, so no `..` can climb out.
fn is_beneath(relative: &str) -> bool {
    let mut parts = Path::new(relative).components();
    parts.clone().next().is_some() && parts.all(|part| matches!(part, std::path::Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use concat_doc::model::Font;

    #[test]
    fn a_first_launch_seeds_every_template_and_writes_the_marker() {
        let scratch = tempfile::tempdir().expect("scratch");
        let config = scratch.path().join("config");
        let report = seed(&config).expect("seeds");
        assert_eq!(report.seeded, bundled_names());
        assert!(report.kept.is_empty());
        let library = config.join("templates");
        assert!(library.join(MARKER).is_file());
        for name in bundled_names() {
            let root = library.join(name);
            assert!(root.join("template.json").is_file(), "{name}");
            assert!(root.join("template.concat").is_file(), "{name}");
            let assets = root.join("assets");
            let carries_font = std::fs::read_dir(&assets)
                .expect("the assets folder")
                .filter_map(|entry| entry.ok())
                .any(|entry| {
                    entry
                        .path()
                        .extension()
                        .is_some_and(|extension| extension == "otf")
                });
            assert!(carries_font, "{name} carries its font");
        }
    }

    #[test]
    fn a_second_launch_leaves_the_library_alone() {
        let scratch = tempfile::tempdir().expect("scratch");
        let config = scratch.path().join("config");
        seed(&config).expect("first seed");
        let name = bundled_names()[0];
        let marker = config.join("templates").join(name).join("edited.txt");
        std::fs::write(&marker, b"mine").expect("edit");

        let report = seed(&config).expect("second seed does nothing");
        assert!(report.seeded.is_empty() && report.kept.is_empty());
        assert_eq!(std::fs::read(&marker).expect("kept"), b"mine");
    }

    #[test]
    fn a_library_with_an_edited_template_keeps_it_and_still_marks_the_seed() {
        let scratch = tempfile::tempdir().expect("scratch");
        let config = scratch.path().join("config");
        let name = bundled_names()[0];
        let existing = config.join("templates").join(name);
        std::fs::create_dir_all(&existing).expect("existing");
        std::fs::write(existing.join("template.json"), b"mine").expect("mine");

        let report = seed(&config).expect("seeds around it");
        assert_eq!(report.kept, vec![name.to_owned()]);
        assert_eq!(
            std::fs::read(existing.join("template.json")).expect("kept"),
            b"mine"
        );
        assert!(config.join("templates").join(MARKER).is_file());
        for other in bundled_names().into_iter().filter(|other| *other != name) {
            assert!(
                config
                    .join("templates")
                    .join(other)
                    .join("template.json")
                    .is_file()
            );
        }
    }

    #[test]
    fn deleting_the_library_resets_the_seed() {
        let scratch = tempfile::tempdir().expect("scratch");
        let config = scratch.path().join("config");
        seed(&config).expect("first seed");
        std::fs::remove_dir_all(config.join("templates")).expect("delete");

        let report = seed(&config).expect("seeds again");
        assert_eq!(report.seeded, bundled_names());
    }

    #[test]
    fn every_bundled_file_is_reachable_by_its_template_and_path() {
        for file in BUNDLED {
            assert_eq!(
                bundled_file(file.template, file.path).map(<[u8]>::len),
                Some(file.bytes.len())
            );
            assert!(!file.bytes.is_empty(), "{}/{}", file.template, file.path);
        }
    }

    #[test]
    fn a_bundled_font_that_is_gone_is_named() {
        let scratch = tempfile::tempdir().expect("scratch");
        let bundle = scratch.path().join("bundle");
        let font = bundle.join("assets").join("face.otf");
        std::fs::create_dir_all(font.parent().expect("a folder")).expect("dirs");
        std::fs::write(&font, b"face").expect("writes");
        let fonts = vec![Font {
            family: "Noto Sans CJK SC".to_owned(),
            path: "assets/face.otf".to_owned(),
        }];
        check_bundled_fonts(&bundle, &fonts).expect("the font is there");

        std::fs::remove_file(&font).expect("removes it");
        let error = check_bundled_fonts(&bundle, &fonts).expect_err("the font is gone");
        assert!(error.contains("Noto Sans CJK SC"), "{error}");
        assert!(error.contains("face.otf"), "{error}");
    }

    #[test]
    fn a_font_outside_the_bundle_is_left_to_the_packer() {
        let scratch = tempfile::tempdir().expect("scratch");
        let fonts = vec![Font {
            family: "Hanken Grotesk".to_owned(),
            path: "/system/fonts/HankenGrotesk-Regular.ttf".to_owned(),
        }];
        check_bundled_fonts(scratch.path(), &fonts).expect("not a bundled path");
    }

    /// The check reads a name, not just a file that happens to be there: a
    /// font that climbs out of `assets/` is refused even when the file it
    /// lands on exists, and the refusal quotes the name, never the file
    /// (audit #8).
    #[test]
    fn a_font_name_that_climbs_out_of_the_assets_folder_is_refused() {
        let scratch = tempfile::tempdir().expect("scratch");
        let bundle = scratch.path().join("bundle");
        std::fs::create_dir_all(bundle.join("assets")).expect("dirs");
        // One step above `assets/`: still inside the template, but not part
        // of its bundle. Two: a file of the host's.
        std::fs::write(bundle.join("secret.otf"), b"not a face").expect("writes");
        std::fs::write(scratch.path().join("host.otf"), b"not a face").expect("writes");

        for path in ["assets/../secret.otf", "assets/../../host.otf"] {
            let fonts = vec![Font {
                family: "Escaping".to_owned(),
                path: path.to_owned(),
            }];
            let error = check_bundled_fonts(&bundle, &fonts)
                .expect_err("a font above assets/ is not the template's");
            assert!(error.contains("Escaping"), "{error}");
            assert!(error.contains(path), "{error}");
            assert!(!error.contains("not a face"), "{error}");
        }
    }
}
