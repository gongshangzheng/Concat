// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Writes every bundled template's `template.json` and `template.concat`.
//!
//! Run from the repository's `src/` after changing a layout:
//!
//! ```text
//! cargo run -p vedit-templates --example make_templates
//! ```
//!
//! The documents are built through the same commands the editor uses, from
//! the layouts [`vedit_templates::layout`] declares, so a checked-in bundle
//! cannot drift into a shape the editor refuses or disagree with the layout
//! a person reads. The bundled media, face, licence and poster are ordinary
//! files beside the document; this example does not rewrite them.

use std::path::PathBuf;

use vedit_templates::layout::{self, HEIGHT, RATE, WIDTH};

fn main() {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("assets").join("templates"));
    for layout in layout::LAYOUTS {
        let folder = root.join(layout.folder);
        std::fs::create_dir_all(&folder).expect("the template folder");

        let document = layout::document(layout);
        std::fs::write(
            folder.join("template.concat"),
            concat_doc::file::write(&document),
        )
        .expect("writes template.concat");
        // The saver keeps the file it replaced beside the new one; a bundle
        // is one document, not a history of this example's runs.
        let _ = std::fs::remove_file(folder.join("template.concat.prev"));

        let manifest = serde_json::json!({
            "name": layout.name,
            "width": WIDTH,
            "height": HEIGHT,
            "rateNum": RATE.num(),
            "rateDen": RATE.den(),
        });
        std::fs::write(
            folder.join("template.json"),
            serde_json::to_vec_pretty(&manifest).expect("encodes template.json"),
        )
        .expect("writes template.json");
        println!("wrote {}", folder.display());
    }
}
