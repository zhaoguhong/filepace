//! Preserve the keys of existing saved searches while sharing detection with
//! browsing, previews and analysis.
use crate::file_kind::Kind;
use std::path::Path;

pub(super) fn category(name: &str, folder: bool) -> &'static str {
    use Kind::*;
    let path = Path::new(name);
    match Kind::for_path(path, folder) {
        Folder => "folder",
        Application | Installer => "apps",
        Picture | Design => "images",
        // R Markdown has historically been a code search in Filepace.
        Markdown
            if path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("rmd")) =>
        {
            "code"
        }
        Pdf | Word | Spreadsheet | Slides | Text | Markdown | Table | Book => "documents",
        Code => "code",
        Audio => "audio",
        Video => "videos",
        Archive => "archives",
        Font | Other => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_search_keys_and_new_image_types() {
        for (file, key) in [
            (".env.local", "code"),
            ("Dockerfile.dev", "code"),
            ("Makefile", "code"),
            ("README", "documents"),
            ("budget.xltm", "documents"),
            ("sheet.ods", "documents"),
            ("film.MTS", "videos"),
            ("data.Rmd", "code"),
            ("draft.markdown", "documents"),
            ("image.HEICS", "images"),
            ("raw.ORF", "images"),
            ("photos.zip", "archives"),
            ("weights.PYI", "code"),
            ("disk.dmg", "apps"),
        ] {
            assert_eq!(category(file, false), key, "{file}");
            assert_eq!(category(file, true), "folder", "{file}");
        }
        assert_eq!(
            category("Notes.app", true),
            if cfg!(target_os = "macos") {
                "apps"
            } else {
                "folder"
            }
        );
    }
}
