use super::{Bounds, Page, page_size};
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Graphics::Imaging::BitmapEncoder,
    Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream},
    UI::Color,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
    core::Error,
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: paired with the successful RoInitialize on this worker.
        unsafe { RoUninitialize() };
    }
}

pub(super) fn render(bytes: Vec<u8>, number: usize, bounds: Bounds) -> Result<Page, String> {
    fn failed(e: Error) -> String {
        format!("无法预览 PDF。{e}")
    }
    // SAFETY: this synchronous function never changes threads and drops all
    // WinRT objects before balancing the initialization in Apartment::drop.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(failed)?;
    let _apartment = Apartment;
    let input = InMemoryRandomAccessStream::new().map_err(failed)?;
    {
        let writer = DataWriter::CreateDataWriter(&input).map_err(failed)?;
        writer.WriteBytes(&bytes).map_err(failed)?;
        if writer
            .StoreAsync()
            .and_then(|op| op.join())
            .map_err(failed)? as usize
            != bytes.len()
        {
            return Err("PDF 内容读取不完整".into());
        }
        writer.DetachStream().map_err(failed)?;
    }
    drop(bytes);
    input.Seek(0).map_err(failed)?;
    let doc = PdfDocument::LoadFromStreamAsync(&input)
        .and_then(|op| op.join())
        .map_err(failed)?;
    let total = doc.PageCount().map_err(failed)? as usize;
    if number > total {
        return Err("PDF 页码超出范围".into());
    }
    let page = doc.GetPage((number - 1) as u32).map_err(failed)?;
    let size = page.Size().map_err(failed)?;
    let (w, h) = page_size(f64::from(size.Width), f64::from(size.Height), bounds)?;
    let options = PdfPageRenderOptions::new().map_err(failed)?;
    options
        .SetBitmapEncoderId(BitmapEncoder::PngEncoderId().map_err(failed)?)
        .map_err(failed)?;
    options
        .SetBackgroundColor(Color {
            A: 255,
            R: 255,
            G: 255,
            B: 255,
        })
        .map_err(failed)?;
    options.SetDestinationWidth(w).map_err(failed)?;
    options.SetDestinationHeight(h).map_err(failed)?;
    let output = InMemoryRandomAccessStream::new().map_err(failed)?;
    page.RenderWithOptionsToStreamAsync(&output, &options)
        .and_then(|op| op.join())
        .map_err(failed)?;
    page.Close().map_err(failed)?;
    let len = output.Size().map_err(failed)?;
    if !(1..=16 * super::MIB).contains(&len) {
        return Err("PDF 预览数据大小无效".into());
    }
    let stream = output.GetInputStreamAt(0).map_err(failed)?;
    let reader = DataReader::CreateDataReader(&stream).map_err(failed)?;
    if reader
        .LoadAsync(len as u32)
        .and_then(|op| op.join())
        .map_err(failed)?
        != len as u32
    {
        return Err("PDF 页面读取不完整".into());
    }
    let mut png = vec![0; len as usize];
    reader.ReadBytes(&mut png).map_err(failed)?;
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("系统返回的 PDF 预览格式无效".into());
    }
    let mut result = super::thumbnail(png, bounds.0, bounds.1)?;
    result.total = total;
    Ok(result)
}

// IShellItemImageFactory respects the system's installed file associations
// and thumbnail providers. Run on an MTA worker and return only owned pixels.
pub(super) fn system(path: &std::path::Path, bounds: Bounds, cover: bool) -> Result<Page, String> {
    use std::{mem::size_of, os::windows::ffi::OsStrExt};
    use windows::{
        Win32::{
            Foundation::SIZE,
            Graphics::Gdi::{
                BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
                GetDIBits, GetObjectW, HBITMAP, ReleaseDC,
            },
            UI::Shell::{
                IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
                SIIGBF_THUMBNAILONLY,
            },
        },
        core::PCWSTR,
    };
    struct Bitmap(HBITMAP);
    impl Drop for Bitmap {
        fn drop(&mut self) {
            // SAFETY: the caller owns the HBITMAP returned by the Shell.
            unsafe {
                let _ = DeleteObject(self.0.into());
            }
        }
    }
    let failure = |e: Error| format!("系统未能生成缩略图。{e}");
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the wide string is terminated and lives until the synchronous
    // call returns. The COM object never leaves its initializing thread.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(failure)?;
    let _apartment = Apartment;
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None) }.map_err(failure)?;
    let size = SIZE {
        cx: bounds.0 as i32,
        cy: bounds.1 as i32,
    };
    let flags = if cover {
        SIIGBF_THUMBNAILONLY
    } else {
        SIIGBF_ICONONLY
    };
    let bitmap = Bitmap(unsafe { factory.GetImage(size, flags) }.map_err(failure)?);
    let mut description = BITMAP::default();
    // SAFETY: the output buffer has exactly the size supplied to GetObjectW.
    if unsafe {
        GetObjectW(
            bitmap.0.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut description).cast()),
        )
    } == 0
    {
        return Err("位图信息不可用".into());
    }
    let (w, h) = (description.bmWidth, description.bmHeight);
    if w <= 0 || h <= 0 || w > size.cx || h > size.cy {
        return Err("系统图标尺寸无效".into());
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biBitCount: 32,
            biPlanes: 1,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut data = vec![0u8; (w * h * 4) as usize];
    // SAFETY: a 32-bit top-down DIB has a 4*w byte stride. No GDI object
    // is selected in the borrowed device context. Release it on this thread.
    let copied = unsafe {
        let dc = GetDC(None);
        if dc.0.is_null() {
            return Err("无法读取系统图标".into());
        }
        let result = GetDIBits(
            dc,
            bitmap.0,
            0,
            h as u32,
            Some(data.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        result
    };
    if copied != h {
        return Err("系统缩略图不完整".into());
    }
    let opaque = data.as_chunks::<4>().0.iter().all(|p| p[3] == 0);
    for px in data.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
        if opaque {
            px[3] = 255;
        }
    }
    super::straight_pixels(data, w as u32, h as u32)
}
