use super::*;
use crate::{
    file_kind::extension,
    tools::{self, Cancel},
};
use std::sync::{Arc, atomic::Ordering};

pub enum Prepared {
    Document(Box<Document>),
    Image(usize, Arc<gpui::RenderImage>),
    Archive(tools::Archive),
}

pub struct Document {
    pub kind: Kind,
    pub details: String,
    pub body: Body,
    pub image: Option<Arc<gpui::RenderImage>>,
    #[cfg(target_os = "macos")]
    pub quick_look: bool,
}

pub enum Body {
    Text(text::Source),
    Office(office::Office),
    Cover,
    Info(String),
}

// Determine the actual file type first. A folder named "draft.pdf" or a
// symlink with an image suffix should never be passed to an image decoder.
pub fn prepare(path: &Path, cancel: &Cancel) -> Result<Prepared, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("无法读取文件。{e}"))?;
    let kind = Kind::for_path(path, meta.is_dir());
    let file = regular(&meta);
    let local = !filepace_engine::is_placeholder(&meta);
    let mut details = kind.label(path);
    if file {
        details.push_str(&format!("  ·  {}", tools::display_size(meta.len())));
    }
    if let Ok(modified) = meta.modified() {
        let time: chrono::DateTime<chrono::Local> = modified.into();
        details.push_str(&format!("  ·  {}", time.format("%Y-%m-%d %H:%M")));
    }
    let mut image = None;
    let body = if meta.is_symlink() {
        details = "符号链接".into();
        Body::Info(format!(
            "指向 {}",
            fs::read_link(path).map_err(|e| e.to_string())?.display()
        ))
    } else if !local {
        Body::Info("此项目尚未下载，请先在系统中下载。".into())
    } else if meta.is_dir() {
        image = system_icon(path, 256).ok();
        #[cfg(target_os = "macos")]
        if kind == Kind::Application
            && let Some(version) = application_version(path)
        {
            details = format!("应用程序  ·  版本 {version}");
        }
        Body::Info(path.display().to_string())
    } else if !file {
        Body::Info("为避免打开设备或特殊文件，仅显示项目信息。".into())
    } else if cancel.load(Ordering::Relaxed) {
        return Err("已取消".into());
    } else if supports(path) {
        let page = render(path, 1)?;
        return Ok(Prepared::Image(page.total, page.into_image()));
    } else if extension(path) == "zip" {
        return tools::archive(path.to_owned(), cancel).map(Prepared::Archive);
    } else if let Some(doc) = office::read(path) {
        Body::Office(doc)
    } else if (kind.is_text() || kind == Kind::Other)
        && let Some(source) = text::source(path, kind, meta.len())?
    {
        details.push_str(&format!("  ·  {}", source.encoding));
        Body::Text(source)
    } else if kind.has_cover()
        && !cancel.load(Ordering::Relaxed)
        && let Ok(page) = cover(path, (1280, 1440))
    {
        image = Some(page);
        Body::Cover
    } else {
        image = system_icon(path, 256).ok();
        Body::Info(
            if cfg!(target_os = "macos") {
                "没有可显示的内容，可尝试系统快速查看。"
            } else {
                "没有可显示的内容，可在资源管理器中定位。"
            }
            .into(),
        )
    };
    Ok(Prepared::Document(Box::new(Document {
        kind,
        details,
        body,
        image: image.map(Page::into_image),
        #[cfg(target_os = "macos")]
        quick_look: file && local,
    })))
}

#[cfg(target_os = "macos")]
fn application_version(path: &Path) -> Option<String> {
    let inner = path.join("Contents");
    if !inner.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let bytes = read_file(open_regular(&inner.join("Info.plist")).ok()?, 1).ok()?;
    let value = plist::Value::from_reader(std::io::Cursor::new(bytes)).ok()?;
    let dict = value.as_dictionary()?;
    let label = dict
        .get("CFBundleShortVersionString")
        .or_else(|| dict.get("CFBundleVersion"))?
        .as_string()?;
    (!label.is_empty() && label.len() < 64 && !label.contains(char::is_control))
        .then(|| label.to_owned())
}
