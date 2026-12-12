use super::*;
use crate::file_kind::extension;

pub struct Artwork {
    pub page: Page,
    pub content: bool,
}

fn available(path: &Path) -> Result<fs::Metadata, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err("跳过重解析点".into());
        }
    }
    if meta.is_symlink()
        || matches!(extension(path).as_str(), "lnk" | "url" | "webloc" | "scf")
        || !(meta.is_file() || meta.is_dir())
        || filepace_engine::is_placeholder(&meta)
    {
        return Err("跳过链接、特殊文件或尚未下载的项目".into());
    }
    Ok(meta)
}

pub fn system_icon(path: &Path, edge: u32) -> Result<Page, String> {
    available(path)?;
    platform::system(path, (edge, edge), false)
}

pub fn cover(path: &Path, bounds: Bounds) -> Result<Page, String> {
    let meta = available(path)?;
    if !regular(&meta) || !path.is_absolute() || meta.len() == 0 {
        return Err("仅预览本地普通文件".into());
    }
    // Quick Look and the Windows Shell require a URL. Limit their automatic
    // requests to local, known media/document types, never scripts or links.
    let kind = Kind::for_path(path, false);
    if !(kind.has_cover() || kind == Kind::Picture) {
        return Err("此格式没有系统封面".into());
    }
    if !matches!(kind, Kind::Audio | Kind::Video) && meta.len() > 256 * MIB {
        return Err("文件超过封面上限".into());
    }
    let page = platform::system(path, bounds, true)?;
    let after = available(path)?;
    if after.len() != meta.len() || after.modified().ok() != meta.modified().ok() {
        return Err("文件已更改".into());
    }
    Ok(page)
}

pub fn artwork(path: &Path, bounds: Bounds, allow_content: bool) -> Option<Artwork> {
    let meta = available(path).ok()?;
    let kind = Kind::for_path(path, meta.is_dir());
    if allow_content && regular(&meta) && meta.len() > 0 {
        let picture = match kind {
            Kind::Picture | Kind::Pdf => render_at(path, 1, bounds).ok(),
            _ if kind.has_cover() && bounds != SMALL => cover(path, bounds).ok(),
            _ => None,
        };
        if let Some(page) = picture {
            return Some(Artwork {
                page,
                content: true,
            });
        }
    }
    let edge = bounds.0.min(bounds.1);
    platform::system(path, (edge, edge), false)
        .ok()
        .map(|page| Artwork {
            page,
            content: false,
        })
}

// Vectors are data, never web pages. Disable both embedded raster payloads
// and the default resolver for arbitrary file paths. No external loads.
pub(super) fn vector(data: &[u8], bounds: Bounds) -> Result<Page, String> {
    use resvg::{
        tiny_skia::{Pixmap, Transform},
        usvg,
    };
    let text = std::str::from_utf8(data).map_err(|_| "SVG 需要 UTF-8 编码")?;
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(text, &options).map_err(|_| "SVG 内容无法读取")?;
    let size = tree.size();
    let scale = (bounds.0 as f32 / size.width()).min(bounds.1 as f32 / size.height());
    if !scale.is_finite() || scale <= 0. {
        return Err("SVG 尺寸无效".into());
    }
    let w = ((size.width() * scale).round() as u32).clamp(1, bounds.0);
    let h = ((size.height() * scale).round() as u32).clamp(1, bounds.1);
    let mut surface = Pixmap::new(w, h).ok_or("无法创建 SVG 预览")?;
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut surface.as_mut(),
    );
    straight_pixels(surface.take(), w, h)
}

pub(super) fn straight_pixels(mut data: Vec<u8>, w: u32, h: u32) -> Result<Page, String> {
    for pixel in data.as_chunks_mut::<4>().0 {
        let a = u32::from(pixel[3]);
        if (1..255).contains(&a) {
            for color in &mut pixel[..3] {
                *color = ((u32::from(*color) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Ok(Page {
        pixels: RgbaImage::from_raw(w, h, data).ok_or("缩略图数据无效")?,
        total: 1,
    })
}
