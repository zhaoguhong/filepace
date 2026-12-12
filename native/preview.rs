//! Read-only previews. Image and PDF decoders use checked file handles.
//! Native Shell providers require a path and are gated separately.
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use std::{
    fs::{self, OpenOptions},
    io::{Cursor, Read},
    path::Path,
};

#[cfg(target_os = "macos")]
#[path = "preview/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "preview/windows.rs"]
mod platform;

use crate::file_kind::Kind;
mod artwork;
mod document;
mod office;
pub use document::{Body, Document, Prepared, prepare};
pub use text::{Formatted, Table};
mod text;
use artwork::straight_pixels;
pub(crate) use artwork::{artwork, cover, system_icon};
pub(crate) type Bounds = (u32, u32);
pub const SMALL: Bounds = (48, 48);
pub const TILE: Bounds = (212, 156);
pub const LARGE_TILE: Bounds = (324, 236);
pub const INSPECTOR: Bounds = (340, 244);
pub const MAX_IMAGE_MIB: u64 = if cfg!(target_os = "macos") { 256 } else { 64 };
const MAX_PDF_MIB: u64 = if cfg!(target_os = "macos") { 512 } else { 64 };

const WIDTH: u32 = 1400;
const HEIGHT: u32 = 1800;
const MIB: u64 = 1024 * 1024;
const DECODE_LIMIT: u64 = 96 * MIB;

#[derive(Debug)]
pub struct Page {
    pub pixels: RgbaImage,
    pub total: usize,
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

fn image_format(format: ImageFormat) -> bool {
    matches!(
        format,
        ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::Gif
            | ImageFormat::Bmp
            | ImageFormat::Ico
            | ImageFormat::Tiff
            | ImageFormat::WebP
    )
}

pub fn supports(path: &Path) -> bool {
    matches!(Kind::for_path(path, false), Kind::Pdf | Kind::Picture)
}

/// Don't deliberately hydrate cloud placeholders just by browsing a folder.
fn resident(path: &Path) -> Result<fs::Metadata, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if filepace_engine::is_placeholder(&meta) || !regular(&meta) {
        return Err("无法自动预览此文件".into());
    }
    Ok(meta)
}

/// Only an explicit request opens the interactive system viewer.
/// Never ask the shell to launch a document, an application or a script.
#[cfg(target_os = "macos")]
pub fn quick_look(path: &Path) -> Result<(), String> {
    use std::process::{Command, Stdio};
    if !path.is_absolute() || resident(path).is_err() {
        return Err("系统快速查看只支持普通文件".into());
    }
    let status = Command::new("/usr/bin/qlmanage")
        .arg("-p")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("无法打开系统快速查看。{e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err("系统快速查看无法读取此文件，可以在访达中定位。".into())
    }
}

pub fn excerpt(path: &Path) -> Option<String> {
    resident(path).ok()?;
    text::excerpt(path)
}

/// Render one page, numbered from 1. Call on a background thread.
pub fn render(path: &Path, page: usize) -> Result<Page, String> {
    render_at(path, page, (WIDTH, HEIGHT))
}

fn render_at(path: &Path, page: usize, bounds: Bounds) -> Result<Page, String> {
    let pdf = is_pdf(path);
    if !supports(path) {
        return Err("暂不支持预览此格式".into());
    }
    if page == 0 || (!pdf && page != 1) {
        return Err("预览页码超出范围".into());
    }
    let file = open_regular(path)?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    let limit = if pdf { MAX_PDF_MIB } else { MAX_IMAGE_MIB };
    if metadata.len() > limit * MIB {
        return Err(format!("文件超过预览上限 {limit} MiB"));
    }
    if filepace_engine::is_placeholder(&metadata) {
        return Err("该文件尚未下载，请先在系统中下载".into());
    }
    if pdf {
        #[cfg(target_os = "macos")]
        return platform::render(&file, page, bounds);
        #[cfg(windows)]
        return platform::render(read_file(file, limit)?, page, bounds);
    }
    if path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("svg"))
    {
        return artwork::vector(&read_file(file, 2)?, bounds);
    }
    #[cfg(target_os = "macos")]
    if let Ok(page) = platform::image(&file, bounds) {
        return Ok(page);
    }
    // Keep a bounded portable fallback for codecs not provided by ImageIO.
    // Do not buffer a large unrecognized file if the platform declined it.
    if !ImageFormat::from_path(path).is_ok_and(image_format) {
        #[cfg(windows)]
        return cover(path, bounds);
        #[cfg(target_os = "macos")]
        return Err("无法解码该图像。可尝试系统快速查看。".into());
    }
    thumbnail(read_file(file, limit.min(48))?, bounds.0, bounds.1)
}

fn regular(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    meta.is_file()
}

pub(crate) fn open_regular(path: &Path) -> Result<fs::File, String> {
    let reject = "只能预览普通文件，不能预览链接或设备";
    let error = |e| format!("无法读取预览文件。{e}");
    let meta = fs::symlink_metadata(path).map_err(error)?;
    if !regular(&meta) {
        return Err(reject.into());
    }
    if filepace_engine::is_placeholder(&meta) {
        return Err("该文件尚未下载，请先在系统中下载".into());
    }
    let mut open = OpenOptions::new();
    open.read(true);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        open.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = open.open(path).map_err(error)?;
    let meta = file.metadata().map_err(error)?;
    if !regular(&meta) || filepace_engine::is_placeholder(&meta) {
        return Err(reject.into());
    }
    Ok(file)
}

fn read_file(file: fs::File, max_mib: u64) -> Result<Vec<u8>, String> {
    let error = |e| format!("无法读取预览文件。{e}");
    let meta = file.metadata().map_err(error)?;
    let limit = max_mib * MIB;
    let too_large = || format!("文件超过预览上限 {max_mib} MiB");
    if meta.len() > limit {
        return Err(too_large());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() as u64 > limit {
        return Err(too_large());
    }
    Ok(bytes)
}

fn thumbnail(bytes: Vec<u8>, width: u32, height: u32) -> Result<Page, String> {
    use image::metadata::Orientation::*;
    let format = image::guess_format(&bytes).map_err(|_| "无法识别图片格式")?;
    if !image_format(format) {
        return Err("暂不支持预览此图片格式".into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(DECODE_LIMIT);
    reader.limits(limits);
    let failed = |e| format!("无法解码图片。{e}");
    let mut decoder = reader.into_decoder().map_err(failed)?;
    let (w, h) = decoder.dimensions();
    if w == 0
        || h == 0
        || u64::from(w) * u64::from(h) > 25_000_000
        || decoder.total_bytes() > DECODE_LIMIT
    {
        return Err("图片尺寸超过预览上限".into());
    }
    // Resize before applying EXIF rotation to avoid allocating a second full-size image.
    let orientation = decoder.orientation().unwrap_or(NoTransforms);
    let (max_w, max_h) = match orientation {
        Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH => (height, width),
        _ => (width, height),
    };
    let mut image = DynamicImage::from_decoder(decoder).map_err(failed)?;
    if w > max_w || h > max_h {
        image = image.thumbnail(max_w, max_h);
    }
    image.apply_orientation(orientation);
    Ok(Page {
        pixels: image.into_rgba8(),
        total: 1,
    })
}

impl Page {
    /// The GPUI atlas expects BGRA. Convert on the decoder worker and hand
    /// the pixels to the view directly, bypassing the global asset cache.
    pub fn into_image(mut self) -> std::sync::Arc<gpui::RenderImage> {
        for pixel in self.pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        std::sync::Arc::new(gpui::RenderImage::new([image::Frame::new(self.pixels)]))
    }
}

fn page_size(width: f64, height: f64, bounds: Bounds) -> Result<(u32, u32), String> {
    if ![width, height]
        .into_iter()
        .all(|x| x.is_finite() && (0.01..=1_000_000.0).contains(&x))
    {
        return Err("PDF 页面尺寸无效".into());
    }
    let scale = (f64::from(bounds.0) / width).min(f64::from(bounds.1) / height);
    Ok((
        (width * scale).round().max(1.0) as u32,
        (height * scale).round().max(1.0) as u32,
    ))
}

#[cfg(test)]
mod tests;

#[cfg(any(feature = "ui-smoke", test))]
pub(crate) mod fixture;
