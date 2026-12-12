use super::fixture::pdf_fixture;
use super::*;
use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
use tempfile::tempdir;

#[test]
fn renders_requested_pdf_page_with_rotation_color_and_white_paper() {
    let root = tempdir().unwrap();
    let file = root.path().join("两页 文件.PDF");
    let bytes = pdf_fixture();
    fs::write(&file, &bytes).unwrap();
    let first = render(&file, 1).unwrap();
    assert_eq!(first.total, 2);
    let picture = first.pixels;
    let (w, h) = picture.dimensions();
    assert!(w < h && w <= WIDTH && h <= HEIGHT);
    let top = picture.get_pixel(w / 2, h / 4);
    assert!(
        top[0] > 200 && top[1] < 70 && top[2] < 70 && top[3] == 255,
        "{top:?}"
    );
    let bottom = picture.get_pixel(w / 2, 3 * h / 4);
    assert!(bottom.0.iter().all(|channel| *channel > 230), "{bottom:?}");

    let second = render(&file, 2).unwrap();
    assert_eq!(second.total, 2);
    let picture = second.pixels;
    let (w, h) = picture.dimensions();
    assert!(w > h && w <= WIDTH && h <= HEIGHT);
    let blue = picture.get_pixel(w / 2, h / 2);
    assert!(blue[0] < 70 && blue[1] < 70 && blue[2] > 200, "{blue:?}");
    assert!(render(&file, 0).is_err());
    assert!(render(&file, 3).is_err());
    assert_eq!(fs::read(&file).unwrap(), bytes);
}

#[cfg(target_os = "macos")]
#[test]
fn first_page_and_rotated_page_are_readable_past_the_old_pdf_limit() {
    use std::io::{Seek, SeekFrom, Write};
    let root = tempdir().unwrap();
    let path = root.path().join("large.pdf");
    let fixture = String::from_utf8(pdf_fixture()).unwrap();
    let (body, trailer) = fixture.split_once("\nxref\n").unwrap();
    let (index, _) = trailer.split_once("startxref\n").unwrap();
    let mut file = fs::File::create(&path).unwrap();
    writeln!(file, "{body}").unwrap();
    // NULs are PDF whitespace. Leave a sparse gap before the cross-reference
    // table, keeping every page object offset valid.
    let offset = 40 * MIB;
    file.seek(SeekFrom::Start(offset)).unwrap();
    writeln!(file, "xref\n{index}startxref\n{offset}\n%%EOF").unwrap();
    let length = file.stream_position().unwrap();
    drop(file);
    let tile = artwork(&path, TILE, true).unwrap();
    assert!(tile.content && tile.page.total == 2);
    let page = render(&path, 2).unwrap();
    assert!(page.pixels.width() > page.pixels.height());
    assert_eq!(fs::metadata(path).unwrap().len(), length);
}

#[test]
fn resizes_transparent_images_and_rejects_invalid_data() {
    let root = tempdir().unwrap();
    let file = root.path().join("large.PNG");
    RgbaImage::from_pixel(2800, 300, Rgba([10, 11, 12, 123]))
        .save(&file)
        .unwrap();
    assert!(supports(&file));
    assert!(!supports(Path::new("readme.md")));
    let page = render(&file, 1).unwrap();
    assert_eq!(page.total, 1);
    let picture = page.pixels;
    assert_eq!(picture.dimensions(), (1400, 150));
    assert_eq!(picture.get_pixel(10, 10)[3], 123);
    assert!(render(&file, 2).is_err());
    fs::write(&file, b"broken").unwrap();
    assert!(render(&file, 1).is_err());
}

#[test]
fn refuses_directories_oversize_files_and_excessive_dimensions() {
    let root = tempdir().unwrap();
    let file = root.path().join("folder.pdf");
    fs::create_dir(&file).unwrap();
    assert!(render(&file, 1).unwrap_err().contains("普通文件"));
    let file = root.path().join("large.pdf");
    fs::File::create(&file)
        .unwrap()
        .set_len(MAX_PDF_MIB * MIB + 1)
        .unwrap();
    assert!(
        render(&file, 1)
            .unwrap_err()
            .contains(&format!("{MAX_PDF_MIB} MiB"))
    );
    let file = root.path().join("wide.png");
    RgbaImage::new(16_385, 1).save(&file).unwrap();
    assert!(render(&file, 1).is_err());
    assert!(page_size(f64::NAN, 1.0, TILE).is_err());
    assert!(page_size(1.0, 0.0, TILE).is_err());
}

#[cfg(unix)]
#[test]
fn refuses_symbolic_links_and_sockets() {
    let root = tempdir().unwrap();
    let file = root.path().join("sample.png");
    let link = root.path().join("link.png");
    RgbaImage::new(16, 16).save(&file).unwrap();
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert!(render(&link, 1).unwrap_err().contains("普通文件"));
    let socket = root.path().join("device.png");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    assert!(render(&socket, 1).unwrap_err().contains("普通文件"));
}

#[test]
fn previews_supported_image_formats_and_applies_camera_orientation() {
    let root = tempdir().unwrap();
    let file = root.path().join("rotated.jpg");
    let mut encoded = Vec::new();
    let mut jpeg = image::codecs::jpeg::JpegEncoder::new(&mut encoded);
    // Little-endian TIFF IFD with orientation tag 0x0112 = 6 (clockwise).
    jpeg.set_exif_metadata(
        b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec(),
    )
    .unwrap();
    jpeg.write_image(&[255; 16 * 20 * 3], 16, 20, ExtendedColorType::Rgb8)
        .unwrap();
    fs::write(&file, encoded).unwrap();
    let result = render(&file, 1).unwrap();
    assert_eq!(result.pixels.dimensions(), (20, 16));

    for extension in ["bmp", "webp", "gif"] {
        let path = root.path().join(format!("image.{extension}"));
        RgbaImage::from_pixel(9, 12, Rgba([24, 48, 72, 255]))
            .save(&path)
            .unwrap();
        let result = render(&path, 1).unwrap();
        assert_eq!(result.pixels.dimensions(), (9, 12));
    }
}

#[test]
fn gpu_image_uses_the_original_alpha_and_bgra_channel_order() {
    let page = Page {
        pixels: RgbaImage::from_pixel(1, 1, Rgba([17, 34, 51, 68])),
        total: 1,
    };
    let image = page.into_image();
    assert_eq!(image.as_bytes(0).unwrap(), [51, 34, 17, 68]);
}

#[test]
fn grid_images_fit_the_pixel_budget_and_do_not_follow_links() {
    let root = tempdir().unwrap();
    let file = root.path().join("poster.png");
    RgbaImage::from_pixel(640, 320, Rgba([255, 32, 10, 240]))
        .save(&file)
        .unwrap();
    let bytes = fs::read(&file).unwrap();
    let grid = artwork(&file, (160, 108), true).unwrap().page;
    assert_eq!(grid.pixels.dimensions(), (160, 80));
    assert_eq!(fs::read(&file).unwrap(), bytes);
    let doc = root.path().join("document.pdf");
    fs::write(&doc, pdf_fixture()).unwrap();
    let preview = artwork(&doc, SMALL, true).unwrap();
    assert!(preview.content && preview.page.pixels.height() <= SMALL.1);
    assert_eq!(preview.page.total, 2);
    #[cfg(unix)]
    {
        let link = root.path().join("link.png");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(artwork(&link, TILE, true).is_none());
    }
}

#[test]
fn internet_shortcuts_are_never_submitted_to_icon_or_cover_providers() {
    let root = tempdir().unwrap();
    for suffix in ["lnk", "URL", "webloc", "scf"] {
        let file = root.path().join(format!("bookmark.{suffix}"));
        fs::write(&file, b"shortcut").unwrap();
        assert!(system_icon(&file, 32).is_err());
        assert!(artwork(&file, TILE, true).is_none());
    }
}

#[test]
fn extracts_office_text_and_cached_cells_in_display_order_without_writing() {
    let root = tempdir().unwrap();
    fixture::documents(root.path());
    let doc = root.path().join("拍摄计划.docx");
    let before = fs::read(&doc).unwrap();
    let parsed = office::read(&doc).unwrap();
    assert!(
        parsed.parts[0]
            .text
            .contains("第二组沿湖岸取景，保留水面倒影。")
    );
    assert_eq!(fs::read(&doc).unwrap(), before);
    let xls = office::read(&root.path().join("预算.xlsx")).unwrap();
    assert_eq!(xls.parts.len(), 2);
    assert_eq!(xls.parts[0].title, "拍摄费用");
    assert_eq!(
        xls.parts[0].table.as_ref().unwrap().rows[1],
        ["交通费", "1200", "往返"]
    );
    assert_eq!(
        xls.parts[0].table.as_ref().unwrap().rows[3],
        ["合计", "1950"]
    );
    assert_eq!(
        xls.parts[1].table.as_ref().unwrap().rows[0],
        ["三脚架", "", "2"]
    );
    let slides = office::read(&root.path().join("行程.pptx")).unwrap();
    assert_eq!(slides.parts[0].text, "山间晨雾");
    assert_eq!(slides.parts[1].text, "湖畔日落");
    assert_eq!(root.path().read_dir().unwrap().count(), 3);
}

#[test]
fn ignores_oversize_office_parts_and_xml_entities() {
    let root = tempdir().unwrap();
    let file = root.path().join("notes.docx");
    for xml in [
        "<doc><t>unfinished".into(),
        r#"<!DOCTYPE doc [<!ENTITY title "test">]><doc><t>&title;</t></doc>"#.into(),
        format!("<doc><t>{}</t></doc>", "a".repeat(2 * 1024 * 1024)),
    ] {
        fixture::zipped(&file, &[("word/document.xml", &xml)]);
        assert!(office::read(&file).is_none());
    }
}

#[test]
fn vectors_ignore_file_and_data_references() {
    let root = tempdir().unwrap();
    let path = root.path().join("local.svg");
    RgbaImage::from_pixel(50, 50, Rgba([0, 0, 255, 255]))
        .save(root.path().join("external.png"))
        .unwrap();
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="50"><rect width="50" height="50" fill="#e03018"/><image x="50" width="50" height="50" xlink:href="{}"/></svg>"##,
        root.path().join("external.png").display()
    );
    fs::write(&path, &svg).unwrap();
    let pixels = artwork(&path, SMALL, true).unwrap().page.pixels;
    assert_eq!(pixels.dimensions(), (48, 24));
    assert_eq!(pixels.get_pixel(2, 2)[0], 224);
    assert_eq!(pixels.get_pixel(35, 15)[3], 0);
    assert_eq!(fs::read_to_string(path).unwrap(), svg);
}

#[cfg(target_os = "macos")]
#[test]
fn system_returns_distinct_real_bundle_icons_and_icons_only_mode_skips_content() {
    let icons = ["Calculator", "TextEdit"].map(|name| {
        let path = std::path::PathBuf::from(format!("/System/Applications/{name}.app"));
        let icon = system_icon(&path, 128).unwrap();
        assert!(icon.pixels.width() <= 128 && icon.pixels.pixels().any(|p| p[3] > 100));
        icon.pixels
    });
    assert!(icons[0].as_raw() != icons[1].as_raw());
    let dir = tempdir().unwrap();
    let file = dir.path().join("image.tiff");
    RgbaImage::from_pixel(62, 48, Rgba([20, 50, 100, 255]))
        .save(&file)
        .unwrap();
    assert!(!artwork(&file, SMALL, false).unwrap().content);
    assert!(artwork(&file, SMALL, true).unwrap().content);
}

#[cfg(target_os = "macos")]
#[test]
fn high_resolution_and_large_files_are_sampled_through_checked_descriptors() {
    let root = tempdir().unwrap();
    let file = root.path().join("large.jpg");
    image::RgbImage::from_pixel(1400, 700, image::Rgb([222, 20, 20]))
        .save(&file)
        .unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(16 * MIB)
        .unwrap();
    for bounds in [SMALL, TILE, INSPECTOR] {
        let picture = artwork(&file, bounds, true).unwrap();
        assert!(picture.content);
        assert_eq!(picture.page.pixels.dimensions(), (bounds.0, bounds.0 / 2));
    }
    assert_eq!(fs::metadata(file).unwrap().len(), 16 * MIB);
}
