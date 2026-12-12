//! Rebuild the desktop assets on macOS with cargo run --locked --example icons.
use image::{
    ExtendedColorType, RgbaImage,
    codecs::ico::{IcoEncoder, IcoFrame},
    imageops::{FilterType, resize},
};
use resvg::{tiny_skia, usvg};
use std::{fs, path::Path, process::Command};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let icons = Path::new(env!("CARGO_MANIFEST_DIR")).join("icons");
    let svg = usvg::Tree::from_data(&fs::read(icons.join("icon.svg"))?, &Default::default())?;
    let mut canvas = tiny_skia::Pixmap::new(1024, 1024).unwrap();
    resvg::render(&svg, tiny_skia::Transform::identity(), &mut canvas.as_mut());
    // Downsample in premultiplied space so the rounded edges stay clean.
    let pixels = RgbaImage::from_raw(1024, 1024, canvas.take()).unwrap();
    let png = |size| {
        let scaled = resize(&pixels, size, size, FilterType::CatmullRom);
        tiny_skia::Pixmap::from_vec(
            scaled.into_raw(),
            tiny_skia::IntSize::from_wh(size, size).unwrap(),
        )
        .unwrap()
        .encode_png()
    };
    let stage = tempfile::tempdir()?;
    let set = stage.path().join("Filepace.iconset");
    fs::create_dir(&set)?;
    for n in [16, 32, 128, 256, 512] {
        fs::write(set.join(format!("icon_{n}x{n}.png")), png(n)?)?;
        fs::write(set.join(format!("icon_{n}x{n}@2x.png")), png(n * 2)?)?;
    }
    let mac = stage.path().join("icon.icns");
    if !Command::new("iconutil")
        .args(["-c", "icns", "-o"])
        .arg(&mac)
        .arg(set)
        .status()?
        .success()
    {
        return Err("iconutil failed".into());
    }
    let mut frames = vec![];
    for n in [16, 20, 24, 32, 40, 48, 64, 96, 128, 256] {
        frames.push(IcoFrame::with_encoded(
            png(n)?,
            n,
            n,
            ExtendedColorType::Rgba8,
        )?);
    }
    let mut ico = Vec::new();
    IcoEncoder::new(&mut ico).encode_images(&frames)?;
    fs::write(icons.join("icon.ico"), ico)?;
    fs::write(icons.join("icon.png"), png(512)?)?;
    fs::copy(mac, icons.join("icon.icns"))?;
    Ok(())
}
