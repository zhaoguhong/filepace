//! Presentation and preview routing. The filesystem still owns entry types:
//! e.g. an app bundle is a directory for copying, but a single item in Finder.
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Application,
    Picture,
    Pdf,
    Word,
    Spreadsheet,
    Slides,
    Markdown,
    Text,
    Code,
    Table,
    Archive,
    Audio,
    Video,
    Font,
    Design,
    Book,
    Installer,
    Other,
}

pub fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub fn package(path: &Path, directory: bool) -> bool {
    cfg!(target_os = "macos")
        && directory
        && matches!(
            extension(path).as_str(),
            "app"
                | "pages"
                | "key"
                | "numbers"
                | "rtfd"
                | "xcodeproj"
                | "xcworkspace"
                | "playground"
                | "photoslibrary"
                | "band"
        )
}

impl Kind {
    pub fn for_path(path: &Path, directory: bool) -> Self {
        use Kind::*;
        if directory && !package(path, true) {
            return Folder;
        }
        if !directory && let Some(base) = path.file_name().and_then(|n| n.to_str()) {
            if [".env.", "dockerfile.", "containerfile."]
                .iter()
                .any(|prefix| {
                    base.get(..prefix.len())
                        .is_some_and(|v| v.eq_ignore_ascii_case(prefix))
                })
            {
                return Code;
            }
            if path.extension().is_none() {
                return match base.to_ascii_lowercase().as_str() {
                    "readme" | "license" | "licence" | "copying" | "notice" => Text,
                    "gemfile" | "rakefile" | ".bashrc" | ".zshrc" | ".bash_profile"
                    | ".zprofile" | ".profile" | "dockerfile" | "containerfile" | "makefile"
                    | "gnumakefile" | ".gitignore" | ".gitattributes" | ".gitmodules"
                    | ".gitkeep" | ".env" | ".editorconfig" => Code,
                    _ => Other,
                };
            }
        }
        match extension(path).as_str() {
            "app" if directory => Application,
            "exe" if cfg!(windows) => Application,
            "jpg" | "jpe" | "jpeg" | "jfif" | "png" | "apng" | "gif" | "webp" | "avif" | "heic"
            | "heif" | "hif" | "heics" | "tif" | "tiff" | "bmp" | "dib" | "ico" | "icns"
            | "jp2" | "jxl" | "psd" | "dng" | "arw" | "cr2" | "cr3" | "raf" | "rw2" | "orf"
            | "nef" | "nrw" | "pef" | "srw" | "raw" | "svg" | "tga" | "exr" | "hdr" | "ppm"
            | "pgm" | "pbm" => Picture,
            "pdf" => Pdf,
            "doc" | "docx" | "docm" | "dot" | "dotx" | "dotm" | "rtf" | "rtfd" | "pages"
            | "odt" | "wps" => Word,
            "xls" | "xlsx" | "xlsm" | "xlsb" | "xlt" | "xltx" | "xltm" | "ods" | "numbers"
            | "et" => Spreadsheet,
            "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "ppsm" | "pot" | "potx" | "potm" | "key"
            | "odp" | "dps" => Slides,
            "md" | "mdown" | "markdown" | "mkd" | "mkdn" | "mdx" | "rmd" | "qmd" => Markdown,
            "txt" | "text" | "log" | "rst" | "org" | "srt" | "vtt" | "tex" | "nfo" => Text,
            "csv" | "tsv" => Table,
            "rs" | "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "c" | "cpp" | "m" | "mm" | "h"
            | "hpp" | "py" | "rb" | "java" | "cs" | "kt" | "go" | "swift" | "php" | "scala"
            | "dart" | "html" | "htm" | "css" | "vue" | "svelte" | "json" | "jsonl" | "jsonc"
            | "xml" | "yaml" | "yml" | "toml" | "ini" | "conf" | "sh" | "bash" | "zsh" | "fish"
            | "ps1" | "bat" | "cmd" | "sql" | "lua" | "scss" | "diff" | "patch" | "xcodeproj"
            | "xcworkspace" | "ex" | "exs" | "erl" | "hrl" | "hs" | "lhs" | "clj" | "cljs"
            | "cljc" | "groovy" | "gradle" | "zig" | "v" | "vb" | "fs" | "fsx" | "fsi" | "asm"
            | "s" | "cts" | "pyw" | "pyi" | "pyx" | "pxd" | "ipynb" | "cc" | "cxx" | "c++"
            | "hh" | "hxx" | "h++" | "csx" | "kts" | "erb" | "rake" | "gemspec" | "phtml" | "r"
            | "jl" | "pl" | "pm" | "sc" | "astro" | "sass" | "less" | "xhtml" | "psm1" | "psd1"
            | "ps1xml" | "dockerfile" | "containerfile" | "mk" | "env" | "json5" | "mhtml"
            | "webarchive" | "cfg" | "plist" | "properties" | "playground" => Code,
            "zip" | "7z" | "rar" | "tar" | "bz" | "bz2" | "gz" | "xz" | "tgz" | "zst" | "tbz2"
            | "lz4" | "txz" | "cab" | "war" | "jar" => Archive,
            "mp3" | "aac" | "m4a" | "m4b" | "wav" | "wave" | "flac" | "aiff" | "aif" | "ogg"
            | "opus" | "wma" | "mid" | "midi" | "alac" | "band" => Audio,
            "mov" | "mp4" | "m4v" | "avi" | "mkv" | "webm" | "mpg" | "mpeg" | "m2ts" | "3gp"
            | "wmv" | "mts" | "flv" => Video,
            "ttf" | "otf" | "ttc" | "woff" | "woff2" => Font,
            "sketch" | "fig" | "ai" | "eps" | "indd" | "xd" | "afdesign" | "psb" | "xcf"
            | "afphoto" => Design,
            "epub" | "mobi" | "azw" | "azw3" | "fb2" | "djvu" => Book,
            "dmg" | "iso" | "pkg" | "msi" | "msix" | "apk" | "deb" | "com" | "appimage" | "scr"
            | "cpl" | "msixbundle" | "appx" | "appxbundle" | "mpkg" | "img" | "vhd" | "vhdx"
            | "vmdk" | "sparseimage" | "sparsebundle" | "app" | "exe" | "rpm" => Installer,
            _ => Other,
        }
    }

    pub fn has_cover(self) -> bool {
        matches!(
            self,
            Self::Video
                | Self::Audio
                | Self::Word
                | Self::Spreadsheet
                | Self::Slides
                | Self::Font
                | Self::Book
                | Self::Design
        )
    }

    pub fn is_text(self) -> bool {
        matches!(self, Self::Markdown | Self::Text | Self::Code | Self::Table)
    }

    pub fn label(self, path: &Path) -> String {
        use Kind::*;
        let ext = extension(path);
        let format = ext.to_uppercase();
        match self {
            Folder => "文件夹".into(),
            Application => "应用程序".into(),
            Picture => format!("{format} 图像"),
            Pdf => "PDF 文稿".into(),
            Word if ext.starts_with("doc") => "Word 文稿".into(),
            Word => format!("{format} 文稿"),
            Spreadsheet if ext.starts_with("xls") => "Excel 表格".into(),
            Spreadsheet => format!("{format} 表格"),
            Slides if ext.starts_with("pp") => "PowerPoint 演示".into(),
            Slides => format!("{format} 演示"),
            Markdown => "Markdown".into(),
            Code if ext.is_empty() => "源代码".into(),
            Text if ext.is_empty() || ext == "txt" => "纯文本".into(),
            Table => format!("{format} 表格"),
            Archive => format!("{format} 压缩包"),
            Audio => format!("{format} 音频"),
            Video => format!("{format} 视频"),
            Font => format!("{format} 字体"),
            Book => format!("{format} 电子书"),
            _ if ext.is_empty() => "文件".into(),
            _ => format!("{format} 文件"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_extension_on_a_folder_never_routes_to_a_document_reader() {
        for (name, kind) in [
            ("图片.HEIC", Kind::Picture),
            ("RAW.NEF", Kind::Picture),
            ("poster.Tiff", Kind::Picture),
            ("README.MarkDown", Kind::Markdown),
            ("财务.XLSX", Kind::Spreadsheet),
            ("计划.docx", Kind::Word),
            ("演示.PPTX", Kind::Slides),
            ("scan.pDf", Kind::Pdf),
            ("sample.tsx", Kind::Code),
            ("海报.svg", Kind::Picture),
            ("影片.MOV", Kind::Video),
            ("归档.zip", Kind::Archive),
        ] {
            assert_eq!(Kind::for_path(Path::new(name), false), kind);
            assert_eq!(Kind::for_path(Path::new(name), true), Kind::Folder);
        }
        assert_eq!(
            package(Path::new("Filepace.app"), true),
            cfg!(target_os = "macos")
        );
        assert!(!package(Path::new("Filepace.app"), false));
    }
}
