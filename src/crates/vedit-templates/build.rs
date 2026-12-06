// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Embeds every file under the repository's `assets/templates/`, grouped by
//! the template folder it belongs to.
//!
//! The binary is the whole application upstream ships: no resource folder
//! travels beside it. Seeding reads these bytes, so a first launch on any
//! machine - a Mac, a Windows PC, a phone with no asset directory of its
//! own - gets the same templates without a packaging step to remember.

use std::path::{Path, PathBuf};

fn main() {
    let repository = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir"))
        .join("..")
        .join("..")
        .join("..");
    let root = repository.join("assets").join("templates");
    println!("cargo:rerun-if-changed={}", root.display());
    if !root.is_dir() {
        panic!("assets/templates/ exists: {}", root.display());
    }

    let mut templates: Vec<PathBuf> = std::fs::read_dir(&root)
        .expect("assets/templates/ is readable")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| !name.starts_with('.'))
        })
        .collect();
    templates.sort();

    let mut table = String::from(
        "/// Every file of every bundled template, in template and path order.\n\
         pub static BUNDLED: &[BundledFile] = &[\n",
    );
    for template in &templates {
        let name = template
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a template folder has a name");
        let mut files = Vec::new();
        walk(template, template, &mut files);
        files.sort();
        for (relative, absolute) in files {
            println!("cargo:rerun-if-changed={}", absolute.display());
            table.push_str(&format!(
                "    BundledFile {{ template: {name:?}, path: {relative:?}, bytes: include_bytes!({:?}) }},\n",
                absolute.display().to_string()
            ));
        }
    }
    table.push_str("];\n");
    let out =
        PathBuf::from(std::env::var("OUT_DIR").expect("out dir")).join("bundled_templates.rs");
    std::fs::write(out, table).expect("write bundled_templates.rs");
}

/// Every file under `folder`, as its path relative to `root` and its path on
/// disk. Dotfiles are part of the template too: a licence may not hide.
fn walk(root: &Path, folder: &Path, files: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.filter_map(|entry| entry.ok()) {
        let path = entry.path();
        if path.is_dir() {
            walk(root, &path, files);
        } else if path.is_file() {
            let relative = path
                .strip_prefix(root)
                .expect("a file under the template")
                .to_string_lossy()
                .replace('\\', "/");
            files.push((relative, path));
        }
    }
}
