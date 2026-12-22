//! Opt-in native rendering check. Run with cargo run --features ui-smoke.
//! All filesystem activity is confined to a new temporary profile and fixtures.
use super::*;
use gpui::test::TestWindowExt;
use gpui::{AnyWindowHandle, Focusable, Keystroke, PlatformInput};

pub(crate) fn fixture() -> std::io::Result<tempfile::TempDir> {
    use std::fs;
    let folder = tempfile::tempdir()?;
    let home = folder.path().join("文稿").join("工作区").join("工作资料");
    fs::create_dir_all(&home)?;
    for dir in ["品牌设计", "项目归档", "摄影作品", "发布素材"] {
        fs::create_dir(home.join(dir))?;
    }
    for (i, file) in [
        "会议纪要.md",
        "旅行计划.txt",
        "月度报表.csv",
        "README.md",
        "设计说明.md",
        "拍摄清单.txt",
    ]
    .iter()
    .enumerate()
    {
        fs::write(
            home.join(file),
            ("Filepace,测试资料\n").repeat((i + 2) * 41),
        )?;
    }
    let image = image::RgbImage::from_fn(960, 540, |x, y| {
        image::Rgb([(x / 5) as u8, (y / 3) as u8, 168])
    });
    image
        .save(home.join("渐变色卡.png"))
        .map_err(std::io::Error::other)?;
    let mut archive = zip::ZipWriter::new(fs::File::create(home.join("发布文档.zip"))?);
    archive.start_file("README.md", zip::write::SimpleFileOptions::default())?;
    std::io::Write::write_all(&mut archive, b"Example")?;
    archive.finish()?;
    fs::write(
        home.join("印刷色样.pdf"),
        crate::preview::fixture::pdf_fixture(),
    )?;
    for (name, bytes) in [
        ("草稿.psd", 320000),
        ("方案.pptx", 181000),
        ("色彩.png", 72000),
    ] {
        fs::write(home.join("品牌设计").join(name), vec![0u8; bytes])?;
    }
    let mut profile = profile::Profile::default();
    profile.preferences.mode = "light".into();
    profile.windows.push(crate::one_window(home.clone()));
    profile.favorites.push(profile::Favorite {
        name: "工作资料".into(),
        path: home,
    });
    profile.save(folder.path()).map_err(std::io::Error::other)?;
    Ok(folder)
}

async fn wait_until(
    cx: &mut gpui::AsyncApp,
    view: &Entity<Files>,
    ready: impl Fn(&Files) -> bool,
    condition: &str,
) {
    for _ in 0..400 {
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
        if view.read_with(cx, |v, _| ready(v)) {
            return;
        }
    }
    panic!("Timed out waiting for {condition}");
}

macro_rules! wait_for {
    ($cx:expr,$view:expr,$test:expr) => {
        wait_until($cx, $view, $test, stringify!($test)).await
    };
}

fn draw(window: &mut Window, cx: &mut App) {
    window.simulate_next_frame(cx);
    window.draw(cx).clear(cx);
}

fn key(key: &'static str, window: &mut Window, cx: &mut App) {
    window.dispatch_event(
        PlatformInput::KeyDown(KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held: false,
            prefer_character_input: false,
        }),
        cx,
    );
}

fn capture(file: &str, window: &mut Window, cx: &mut App) {
    draw(window, cx);
    #[cfg(target_os = "macos")]
    {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        use std::io::{BufWriter, Write};

        if std::env::var("FILEPACE_SMOKE_CAPTURE").is_ok_and(|filter| !file.contains(&filter)) {
            return;
        }
        let root = std::env::var_os("FILEPACE_SMOKE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/smoke"));
        std::fs::create_dir_all(&root).unwrap();
        let frame = window.render_to_image().expect("render Metal frame");
        let mut output = BufWriter::new(std::fs::File::create(root.join(file)).unwrap());
        // A fixed lossless filter avoids testing alternatives per scanline
        // on the UI thread in an unoptimized smoke build.
        frame
            .write_with_encoder(PngEncoder::new_with_quality(
                &mut output,
                CompressionType::Fast,
                FilterType::Sub,
            ))
            .unwrap();
        output.flush().unwrap();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = file;
}

mod appearance;
mod comparison;
mod explorer_pages;
mod failures;
mod file_ops;
mod history;
mod marquee;
mod navigation;
mod organize;
mod panes;
mod previews;
mod recovery;
mod retries;
mod sidebar_menu;
mod sidebar_tree;
mod terminal;
mod undo;
mod visuals;
mod windows;
mod workspace;

pub(super) fn run(task: gpui::Task<gpui::Result<(AnyWindowHandle, Entity<Files>)>>, cx: &App) {
    cx.spawn(async move |cx| {
        let (handle, view) = task.await.expect("open a GPUI window");
        wait_for!(cx, &view, |v| !v.browser.tab(0).loading);
        let root = view.read_with(cx, |v, _| v.shared.borrow().dir.clone());
        if let Ok(which) = std::env::var("FILEPACE_SMOKE_ONLY") {
            match which.as_str() {
                "terminal" => terminal::check(handle, &view, cx).await,
                "references" => workspace::references(handle, &view, cx),
                "retries" => retries::check(&root, handle, &view, cx).await,
                "undo" => undo::check(&root, handle, &view, cx).await,
                "recovery" => recovery::check(&root, cx).await,
                "history" => history::check(&root, handle, &view, cx).await,
                "failures" => failures::check(&root, handle, &view, cx).await,
                "panes" => panes::check(&root, handle, &view, cx).await,
                "explorer" => explorer_pages::check(&root, handle, &view, cx).await,
                "sidebar-tree" => sidebar_tree::check(&root, handle, &view, cx).await,
                "pdf" => previews::pdf_pages(handle, &view, 0, cx).await,
                _ => panic!("Unknown smoke scenario: {which}"),
            }
            finish(handle, view, cx).await;
            return;
        }
        terminal::check(handle, &view, cx).await;
        marquee::check(handle, &view, cx);
        workspace::references(handle, &view, cx);
        workspace::check(handle, &view, cx).await;
        previews::check(handle, &view, cx).await;
        comparison::check(&root, handle, &view, cx).await;
        organize::check(&root, handle, &view, cx).await;
        navigation::check(&root, handle, &view, cx).await;
        failures::check(&root, handle, &view, cx).await;
        retries::check(&root, handle, &view, cx).await;
        undo::check(&root, handle, &view, cx).await;
        recovery::check(&root, cx).await;
        history::check(&root, handle, &view, cx).await;
        windows::check(&root, handle, &view, cx).await;
        visuals::check(&root, handle, &view, cx).await;
        file_ops::check(&root, handle, &view, cx).await;
        sidebar_tree::check(&root, handle, &view, cx).await;
        explorer_pages::check(&root, handle, &view, cx).await;
        panes::check(&root, handle, &view, cx).await;
        eprintln!("Filepace UI smoke OK");
        finish(handle, view, cx).await;
    })
    .detach();
}

// Use the same close path as the last real Filepace window. In particular,
// Windows needs the HWND to be removed while its message loop is still alive.
async fn finish(handle: AnyWindowHandle, view: Entity<Files>, cx: &mut gpui::AsyncApp) {
    wait_for!(cx, &view, |v| !v.engine.has_active()
        && (0..=usize::from(v.browser.split))
            .all(|side| !v.browser.tab(side).loading));
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            view.update(cx, |files, cx| {
                assert!(files.allow_close(cx), "{}", files.message)
            });
            drop(view);
            w.remove_window();
        })
        .expect("close the smoke window");
    eprintln!("Filepace smoke window closed");
}
