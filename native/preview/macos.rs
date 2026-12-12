use super::{Bounds, Page, page_size};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGDataProvider, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGInterpolationQuality, CGPDFBox, CGPDFDocument, CGPDFPage,
};
use std::{
    ffi::{CString, c_char},
    fs::File,
    os::unix::{ffi::OsStrExt, io::AsRawFd},
    path::Path,
    ptr::NonNull,
};

unsafe extern "C" {
    fn fp_provider(fd: i32, length: i64) -> *mut CGDataProvider;
    fn fp_image(provider: &CGDataProvider, width: u32, height: u32) -> *mut CGImage;
    fn fp_icon(path: *const c_char, edge: u32) -> *mut CGImage;
    fn fp_quick_thumbnail(
        path: *const c_char,
        width: u32,
        height: u32,
        millis: u32,
    ) -> *mut CGImage;
}

fn provider(file: &File) -> Result<CFRetained<CGDataProvider>, String> {
    let length = file.metadata().map_err(|e| e.to_string())?.len();
    let length = i64::try_from(length).map_err(|_| "文件过大")?;
    // SAFETY: the descriptor is valid for the duration of fp_provider.
    // Core Graphics owns a duplicate until its releaseInfo callback runs.
    let ptr = unsafe { fp_provider(file.as_raw_fd(), length) };
    let ptr = NonNull::new(ptr).ok_or("无法打开预览数据源")?;
    Ok(unsafe { CFRetained::from_raw(ptr) })
}

pub(super) fn image(file: &File, bounds: Bounds) -> Result<Page, String> {
    let provider = provider(file)?;
    // SAFETY: ImageIO retains the provider for as long as it needs it.
    let ptr = unsafe { fp_image(&provider, bounds.0, bounds.1) };
    raster(ptr, bounds)
}

pub(super) fn system(path: &Path, bounds: Bounds, cover: bool) -> Result<Page, String> {
    let file = CString::new(path.as_os_str().as_bytes()).map_err(|_| "文件路径无效")?;
    // SAFETY: both calls consume a valid, zero-terminated path synchronously.
    // The Quick Look callback captures only its own Objective-C objects.
    let ptr = unsafe {
        if cover {
            fp_quick_thumbnail(
                file.as_ptr(),
                bounds.0,
                bounds.1,
                if bounds.0 > 400 { 3500 } else { 950 },
            )
        } else {
            fp_icon(file.as_ptr(), bounds.0.max(bounds.1))
        }
    };
    raster(ptr, bounds)
}

fn raster(ptr: *mut CGImage, bounds: Bounds) -> Result<Page, String> {
    let ptr = NonNull::new(ptr).ok_or("系统没有提供此文件的预览")?;
    // SAFETY: each non-null bridge result has a +1 retain count.
    let cg = unsafe { CFRetained::from_raw(ptr) };
    let w = CGImage::width(Some(&cg));
    let h = CGImage::height(Some(&cg));
    if w == 0 || h == 0 {
        return Err("图像为空".into());
    }
    let ratio = (bounds.0 as f64 / w as f64)
        .min(bounds.1 as f64 / h as f64)
        .min(1.);
    let rw = (w as f64 * ratio).round().max(1.) as u32;
    let rh = (h as f64 * ratio).round().max(1.) as u32;
    let rgb = CGColorSpace::new_device_rgb().ok_or("无法创建预览色彩空间")?;
    let mut rgba = vec![0; (rw * rh * 4) as usize];
    // SAFETY: the tightly-packed pixel buffer outlives the bitmap context.
    let bitmap = unsafe {
        CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            rw as usize,
            rh as usize,
            8,
            rw as usize * 4,
            Some(&rgb),
            CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0,
        )
    }
    .ok_or("无法创建预览画布")?;
    CGContext::set_interpolation_quality(Some(&bitmap), CGInterpolationQuality::High);
    CGContext::draw_image(
        Some(&bitmap),
        CGRect::new(CGPoint::ZERO, CGSize::new(rw as f64, rh as f64)),
        Some(&cg),
    );
    drop(bitmap);
    super::straight_pixels(rgba, rw, rh)
}

pub(super) fn render(file: &File, number: usize, bounds: Bounds) -> Result<Page, String> {
    // Avoid sending mislabeled binaries to the system PDF parser, which
    // also emits a process-wide diagnostic even for ordinary broken files.
    use std::os::unix::fs::FileExt;
    let mut header = [0u8; 1024];
    let n = file.read_at(&mut header, 0).map_err(|e| e.to_string())?;
    if !header[..n].windows(5).any(|s| s == b"%PDF-") {
        return Err("文件缺少 PDF 标识，可能已损坏。".into());
    }
    let provider = provider(file)?;
    let doc = CGPDFDocument::with_provider(Some(&provider)).ok_or("无法打开 PDF")?;
    if !CGPDFDocument::is_unlocked(Some(&doc)) {
        return Err("此 PDF 需要密码，请在系统应用中打开".into());
    }
    let total = CGPDFDocument::number_of_pages(Some(&doc));
    if number > total {
        return Err("PDF 页码超出范围".into());
    }
    let page = CGPDFDocument::page(Some(&doc), number).ok_or("无法读取 PDF 页面")?;
    let crop = CGPDFBox::CropBox;
    let size = CGPDFPage::box_rect(Some(&page), crop).size;
    let display = if CGPDFPage::rotation_angle(Some(&page)).rem_euclid(180) == 90 {
        CGSize::new(size.height, size.width)
    } else {
        size
    };
    let (w, h) = page_size(display.width, display.height, bounds)?;
    let viewport = CGRect::new(CGPoint::ZERO, display);
    let transform = CGPDFPage::drawing_transform(Some(&page), crop, viewport, 0, true);
    let rgb = CGColorSpace::new_device_rgb().ok_or("无法创建预览色彩空间")?;
    let row_bytes = w as usize * 4;
    let mut rgba = vec![255; row_bytes * h as usize];
    // SAFETY: the opaque white RGBA backing store is exactly row_bytes * h
    // bytes. It stays allocated and exclusively held until the context drops.
    let context = unsafe {
        CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            w as usize,
            h as usize,
            8,
            row_bytes,
            Some(&rgb),
            CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0,
        )
    }
    .ok_or("无法创建 PDF 预览画布")?;
    // The page transform centers smaller pages without upscaling them.
    // Apply the point-to-pixel scale explicitly for Retina previews.
    CGContext::scale_ctm(
        Some(&context),
        f64::from(w) / display.width,
        f64::from(h) / display.height,
    );
    CGContext::concat_ctm(Some(&context), transform);
    CGContext::draw_pdf_page(Some(&context), Some(&page));
    drop(context);
    Ok(Page {
        pixels: image::RgbaImage::from_raw(w, h, rgba).ok_or("PDF 页面数据不完整")?,
        total,
    })
}
