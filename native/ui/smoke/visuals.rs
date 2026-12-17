//! End-to-end preview checks confined to a temporary folder.
use super::*;
use crate::preview::{self, Body, Formatted, INSPECTOR, SMALL, TILE, fixture};
use std::fs;

const PHOTO: &str = "山间日出.png";
const NOTES: &str = "拍摄手记.md";
const PDF: &str = "色彩手册.pdf";
const BUNDLE: &str = "Filepace.app";
const MARKDOWN: &str = r#"# 湖畔拍摄手记

清晨的湖面比预想中平静。先拍 **远山的轮廓**，再等第一束光照到岸边。

## 出发前

- 检查电池和存储卡
- 带上三脚架，留出长曝光的时间

> 湖面起风之前，先拍一组倒影。

| 场景 | 时间 | 镜头 |
| --- | --- | --- |
| 日出 | 06:40 | 35 mm |
| 林间 | 08:15 | 50 mm |

文件名保留原始编号，例如 `Lake_024`。
"#;

fn fixture_files(dir: &Path) {
    fs::create_dir_all(dir.join("精选")).unwrap();
    fs::write(dir.join(NOTES), MARKDOWN).unwrap();
    fs::write(dir.join(PDF), fixture::guide()).unwrap();
    fs::write(
        dir.join("照片清单.csv"),
        "编号,地点,焦距,备注\n01,山口,35 mm,晨雾\n02,湖心,50 mm,倒影\n03,林间小路,85 mm,逆光",
    )
    .unwrap();
    fs::write(
        dir.join("参数.json"),
        r#"{"title":"冬季","lenses":[24,35,50],"iso":400}"#,
    )
    .unwrap();
    fixture::documents(dir);
    fixture::zipped(&dir.join("底片.zip"), &[("说明.txt", "存档")]);
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 400" width="600" height="400"><defs><linearGradient id="sky" x1="0%" y1="0%" x2="0%" y2="100%"><stop stop-color="#ff7861"/><stop offset="0.7" stop-color="#ffd78e"/></linearGradient></defs><rect width="600" height="400" fill="url(#sky)"/><circle cx="390" cy="170" r="77" fill="#fff4d6"/><path d="M0 230L140 138 350 258 510 191 600 245V400H0Z" fill="#bd6068"/><path d="M0 215L80 198 300 305 535 211 600 184V400H0Z" fill="#713962"/><path d="M0 260L210 318 331 301 402 310 600 248V400H0Z" fill="#29294c"/></svg>"##;
    let path = dir.join("蓝调.svg");
    fs::write(&path, svg).unwrap();
    let img = preview::render(&path, 1).unwrap().pixels;
    img.save(dir.join(PHOTO)).unwrap();
    let cool = svg
        .replace("#ff7861", "#5c8cf3")
        .replace("#ffd78e", "#b6e5ed")
        .replace("#bd6068", "#618ec7")
        .replace("#713962", "#366a99")
        .replace("#29294c", "#1e3957");
    fs::write(&path, &cool).unwrap();
    let mut other = image::DynamicImage::ImageRgba8(preview::render(&path, 1).unwrap().pixels)
        .fliph()
        .to_rgb8();
    for pixel in other.pixels_mut() {
        pixel.0.rotate_left(1);
    }
    other.save(dir.join("湖岸.jpg")).unwrap();
    #[cfg(target_os = "macos")]
    {
        let contents = dir.join(BUNDLE).join("Contents");
        fs::create_dir_all(contents.join("Resources")).unwrap();
        // NSWorkspace overlays a prohibited symbol on incomplete bundles.
        // Supply a valid Mach-O for this fixture. It is never launched.
        fs::create_dir(contents.join("MacOS")).unwrap();
        fs::copy("/usr/bin/true", contents.join("MacOS/Sample")).unwrap();
        fs::write(
            contents.join("Resources/Icon.icns"),
            include_bytes!("../../../icons/icon.icns"),
        )
        .unwrap();
        fs::write(
            contents.join("Info.plist"),
            r#"<plist version="1.0"><dict>
           <key>CFBundlePackageType</key><string>APPL</string>
           <key>CFBundleIdentifier</key><string>app.filepace.smoke</string>
           <key>CFBundleExecutable</key><string>Sample</string>
           <key>CFBundleIconFile</key><string>Icon.icns</string>
           <key>CFBundleShortVersionString</key><string>0.15</string>
           </dict></plist>"#,
        )
        .unwrap();
        let result = std::process::Command::new("/usr/bin/sips")
            .args(["-s", "format", "heic"])
            .arg(dir.join(PHOTO))
            .arg("--out")
            .arg(dir.join("山景.heic"))
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

fn available(v: &Files, name: &str, bounds: preview::Bounds, content: bool) -> bool {
    v.browser
        .entries(0)
        .iter()
        .find(|e| e.name == name)
        .is_some_and(|e| v.thumbnails.borrow().has(e, bounds, content))
}

fn select(view: &Entity<Files>, wa: &mut Window, cx: &mut App, name: &str) {
    view.update(cx, |v, cx| {
        let i = v
            .browser
            .entries(0)
            .iter()
            .position(|e| e.name == name)
            .unwrap();
        v.browser.select(0, i, false, false);
        v.focus.focus(wa, cx);
        v.scroll[0].scroll_to_item(i / v.grid_columns(wa), ScrollStrategy::Nearest);
        cx.notify();
    });
    draw(wa, cx);
}

// Some checks rely on work scheduled by layout (virtual rows, Markdown).
// Drive frames explicitly when the OS has occluded the smoke window.
async fn wait_for_layout(
    handle: AnyWindowHandle,
    cx: &mut gpui::AsyncApp,
    view: &Entity<Files>,
    mut ready: impl FnMut(&Files) -> bool,
    condition: &str,
) {
    for _ in 0..400 {
        if view.read_with(cx, |v, _| ready(v)) {
            return;
        }
        handle.update(cx, |_, w, cx| draw(w, cx)).unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    panic!("Timed out waiting for {condition}");
}

pub(super) async fn check(
    root: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    let dir = root.join("冬日采风");
    fixture_files(&dir);
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                v.dismiss(w, cx);
                v.focus_pane(0);
                if v.browser.split {
                    v.act(Action::Split, w, cx);
                }
                if Theme::global(cx).is_dark() {
                    v.act(Action::DarkMode, w, cx);
                }
                if v.shared.borrow().profile.preferences.density == "compact" {
                    v.act(Action::Compact, w, cx);
                }
                v.act(Action::Go(dir.clone()), w, cx);
                v.act(Action::View(View::Grid), w, cx);
            });
            draw(w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading);
    // Directory refreshes replace entry identities. Keep driving layout
    // until all the thumbnails belong to the same, current set of rows.
    let common = |v: &Files| {
        !v.browser.tab(0).loading
            && [PHOTO, PDF, "蓝调.svg", "湖岸.jpg"]
                .iter()
                .all(|name| available(v, name, TILE, true))
    };
    #[cfg(target_os = "macos")]
    let mut previous = None;
    wait_for_layout(
        handle,
        cx,
        view,
        |v| {
            let ready = common(v);
            #[cfg(target_os = "macos")]
            {
                let icon = available(v, BUNDLE, TILE, false);
                let heic = available(v, "山景.heic", TILE, true);
                let idle = v.thumbnails.borrow().idle();
                let current = (ready, icon, heic, idle);
                if previous != Some(current) {
                    eprintln!("Grid previews: common={ready} app={icon} heic={heic} idle={idle}");
                    previous = Some(current);
                }
                ready && icon && heic && idle
            }
            #[cfg(not(target_os = "macos"))]
            ready
        },
        "initial grid thumbnails",
    )
    .await;
    handle
        .update(cx, |_, w, cx| {
            select(view, w, cx, PHOTO);
            capture("visual-grid.png", w, cx);
            w.click(("grid-larger", 0usize), cx);
            draw(w, cx);
            assert_eq!(view.read(cx).browser.tab(0).grid_size, GridSize::Large);
        })
        .unwrap();
    wait_for_layout(
        handle,
        cx,
        view,
        |v| available(v, PHOTO, preview::LARGE_TILE, true) && v.thumbnails.borrow().idle(),
        "large grid thumbnails",
    )
    .await;
    handle
        .update(cx, |_, w, cx| {
            capture("visual-large.png", w, cx);
            let session = view.read(cx).snapshot();
            let data = serde_json::to_vec(&session).unwrap();
            let restored: profile::Window = serde_json::from_slice(&data).unwrap();
            assert_eq!(
                restored.left.tabs[restored.left.active].restore().grid_size,
                GridSize::Large
            );
            assert_eq!(view.read(cx).browser.single_entry(0).unwrap().name, PHOTO);
            w.click(("grid-smaller", 0usize), cx);
            draw(w, cx);
            key(if cfg!(windows) { "ctrl--" } else { "cmd--" }, w, cx);
            assert_eq!(view.read(cx).browser.tab(0).grid_size, GridSize::Small);
            key(if cfg!(windows) { "ctrl-0" } else { "cmd-0" }, w, cx);
            assert_eq!(view.read(cx).browser.tab(0).grid_size, GridSize::Medium);
            view.update(cx, |v, cx| v.act(Action::View(View::List), w, cx));
            draw(w, cx);
        })
        .unwrap();
    wait_for_layout(
        handle,
        cx,
        view,
        |v| {
            available(v, PHOTO, SMALL, true)
                && available(v, PDF, SMALL, true)
                && v.thumbnails.borrow().idle()
        },
        "photo and PDF after changing from grid to list",
    )
    .await;
    handle
        .update(cx, |_, w, cx| {
            capture("visual-list.png", w, cx);
            view.update(cx, |v, cx| v.act(Action::Compact, w, cx));
            capture("visual-compact.png", w, cx);
            view.update(cx, |v, cx| {
                v.act(Action::Compact, w, cx);
                v.act(Action::Thumbnails, w, cx);
            });
            draw(w, cx);
        })
        .unwrap();
    wait_for_layout(
        handle,
        cx,
        view,
        |v| available(v, PHOTO, SMALL, false) && v.thumbnails.borrow().count() == 0,
        "system icon after disabling thumbnails",
    )
    .await;
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                assert!(!v.shared.borrow().profile.preferences.show_thumbnails);
                v.act(Action::Thumbnails, w, cx);
                v.act(Action::View(View::Columns), w, cx);
            });
            draw(w, cx);
        })
        .unwrap();
    wait_for_layout(
        handle,
        cx,
        view,
        |v| available(v, PHOTO, INSPECTOR, true) && available(v, PHOTO, SMALL, true),
        "photo inspector and column after enabling thumbnails",
    )
    .await;
    handle
        .update(cx, |_, w, cx| {
            capture("visual-column.png", w, cx);
            key("space", w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::Image { .. }));
    handle
        .update(cx, |_, w, cx| {
            capture("visual-photo.png", w, cx);
            key("space", w, cx);
            view.update(cx, |v, cx| v.act(Action::View(View::List), w, cx));
            select(view, w, cx, PDF);
            key("space", w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(
        v.panel,
        Panel::Image {
            page: 1,
            total: 2,
            ..
        }
    ));
    handle
        .update(cx, |_, w, cx| {
            capture("visual-pdf.png", w, cx);
            w.click("zoom-width", cx);
            assert!(view.read(cx).preview_zoom == panels::Zoom::Width);
            capture("visual-pdf-width.png", w, cx);
            assert!(view.read(cx).preview_scroll.max_offset().y > px(0.));
            w.click("zoom-fit", cx);
            assert!(view.read(cx).preview_zoom == panels::Zoom::Fit);
            w.click("zoom-in", cx);
            assert!(matches!(view.read(cx).preview_zoom, panels::Zoom::Step(1)));
            key(if cfg!(windows) { "ctrl-0" } else { "cmd-0" }, w, cx);
            assert!(view.read(cx).preview_zoom == panels::Zoom::Fit);
            w.click("page-next", cx);
            // The previous page stays visible. A rapid reversal must not
            // flash a loading dialog or publish an obsolete page.
            assert!(matches!(
                view.read(cx).panel,
                Panel::Image {
                    page: 1,
                    pending: Some(2),
                    ..
                }
            ));
            key("left", w, cx);
            assert!(matches!(
                view.read(cx).panel,
                Panel::Image {
                    page: 1,
                    pending: Some(1),
                    ..
                }
            ));
            key("right", w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(
        v.panel,
        Panel::Image {
            page: 2,
            total: 2,
            ..
        }
    ));
    handle
        .update(cx, |_, w, cx| {
            key("left", w, cx);
            key("space", w, cx);
            assert!(matches!(view.read(cx).panel, Panel::None));
        })
        .unwrap();
    for (file, shot) in [
        (NOTES, "markdown"),
        ("照片清单.csv", "csv"),
        ("参数.json", "json"),
        ("拍摄计划.docx", "word"),
        ("预算.xlsx", "excel"),
        ("行程.pptx", "slides"),
        (BUNDLE, "application"),
    ] {
        if !cfg!(target_os = "macos") && file == BUNDLE {
            continue;
        }
        handle
            .update(cx, |_, w, cx| {
                select(view, w, cx, file);
                key("space", w, cx);
            })
            .unwrap();
        wait_for!(cx, view, |v| matches!(v.panel, Panel::Document { .. }));
        handle.update(cx,|_,w,cx|{
            let Panel::Document{data,..}=&view.read(cx).panel else {unreachable!()};
            match shot {
                "markdown"=>assert!(matches!(&data.body,Body::Text(t) if matches!(t.formatted,Some(Formatted::Markdown)) && t.text==MARKDOWN)),
                "application"=>assert!(data.details.contains("0.15") && data.image.is_some()),
                "csv"|"json"=>assert!(matches!(&data.body,Body::Text(t) if t.formatted.is_some())),
                _=>assert!(matches!(data.body,Body::Office(_))),
            }
            draw(w,cx);
        }).unwrap();
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
        handle
            .update(cx, |_, w, cx| {
                capture(&format!("visual-{shot}.png"), w, cx);
                if matches!(shot, "markdown" | "csv" | "json") {
                    w.click("toggle-source", cx);
                    assert!(matches!(
                        view.read(cx).panel,
                        Panel::Document { source: true, .. }
                    ));
                    if file == NOTES {
                        capture("visual-markdown-source.png", w, cx);
                    }
                    draw(w, cx);
                    w.click("toggle-source", cx);
                } else if shot == "excel" {
                    w.click("sheet-next", cx);
                    assert!(matches!(
                        view.read(cx).panel,
                        Panel::Document { sheet: 1, .. }
                    ));
                }
                key("space", w, cx);
                assert!(matches!(view.read(cx).panel, Panel::None));
            })
            .unwrap();
    }
    assert_eq!(fs::read_to_string(dir.join(NOTES)).unwrap(), MARKDOWN);
    assert_eq!(fs::read(dir.join(PDF)).unwrap(), fixture::guide());
    #[cfg(target_os = "macos")]
    {
        handle
            .update(cx, |_, w, cx| {
                view.update(cx, |v, cx| {
                    assert!(v.browser.single_entry(0).unwrap().package());
                    v.open_commands(Some(point(px(260.), px(145.))), w, cx);
                });
                capture("visual-package.png", w, cx);
                w.click(("cmd-row", 1usize), cx);
                assert_eq!(view.read(cx).browser.tab(0).path, dir.join(BUNDLE));
            })
            .unwrap();
        wait_for!(cx, view, |v| v
            .browser
            .entries(0)
            .iter()
            .any(|e| e.name == "Contents"));
    }
    scroll_and_refresh(root, handle, view, cx).await;
    #[cfg(target_os = "macos")]
    {
        // Optional visual comparison against genuine built-in app bundles.
        // No application is opened and no operations are submitted.
        if std::env::var_os("FILEPACE_SMOKE_SYSTEM_APPS").is_some() {
            handle
                .update(cx, |_, w, cx| {
                    view.update(cx, |v, cx| {
                        v.act(Action::Go("/System/Applications".into()), w, cx);
                        v.act(Action::View(View::Grid), w, cx);
                    });
                    draw(w, cx);
                })
                .unwrap();
            wait_for!(cx, view, |v| !v.browser.tab(0).loading);
            handle.update(cx, |_, w, cx| draw(w, cx)).unwrap();
            wait_for!(cx, view, |v| available(v, "Calculator.app", TILE, false)
                && v.thumbnails.borrow().idle());
            handle
                .update(cx, |_, w, cx| capture("visual-system-apps.png", w, cx))
                .unwrap();
        }
    }
}

// Switch view and replace the last photo at the same path, with a busy
// thumbnail queue. A filename-only cache or a late page must fail this check.
async fn scroll_and_refresh(
    root: &Path,
    handle: AnyWindowHandle,
    view: &Entity<Files>,
    cx: &mut gpui::AsyncApp,
) {
    const N: usize = 640;
    let dir = root.join("连拍");
    fs::create_dir(&dir).unwrap();
    let photo = |red: bool| {
        let color = if red { [240, 40, 50] } else { [22, 70, 230] };
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(100, 60, image::Rgb(color))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    };
    let red = photo(true);
    let blue = photo(false);
    for i in 1..=N {
        fs::write(
            dir.join(format!("照片-{i:04}.png")),
            if i < N { &red } else { &blue },
        )
        .unwrap();
    }
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                v.act(Action::Go(dir.clone()), w, cx);
                v.act(Action::View(View::Grid), w, cx);
            });
            draw(w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading
        && v.browser.entries(0).len() == N);
    handle
        .update(cx, |_, w, cx| {
            draw(w, cx);
            super::marquee::edge(view, w, cx);
            let offset = |cx: &App| view.read(cx).scroll[0].0.borrow().base_handle.offset().y;
            key("home", w, cx);
            draw(w, cx);
            assert_eq!(offset(cx), px(0.));
            key("pagedown", w, cx);
            draw(w, cx);
            let down = offset(cx);
            assert!(down < px(0.));
            key("end", w, cx);
            draw(w, cx);
            let bottom = offset(cx);
            assert!(bottom < down);
            key("pageup", w, cx);
            draw(w, cx);
            assert!(offset(cx) > bottom);
            for index in [128, 255, 490, 47, 532, 1, N - 1] {
                view.update(cx, |v, cx| {
                    v.scroll[0].scroll_to_item(index / v.grid_columns(w), ScrollStrategy::Nearest);
                    cx.notify();
                });
                draw(w, cx);
            }
        })
        .unwrap();
    let last = |v: &Files, bounds| {
        let e = v.browser.entries(0).last()?;
        v.thumbnails.borrow().sample(e, bounds)
    };
    wait_for_layout(
        handle,
        cx,
        view,
        |v| last(v, TILE).is_some_and(|[r, _, b]| b > r),
        "last photo in grid view",
    )
    .await;
    handle
        .update(cx, |_, w, cx| {
            assert!(view.read(cx).thumbnails.borrow().count() < N / 2);
            select(view, w, cx, "照片-0640.png");
            view.update(cx, |v, cx| v.act(Action::View(View::List), w, cx));
            draw(w, cx);
        })
        .unwrap();
    wait_for_layout(
        handle,
        cx,
        view,
        |v| last(v, SMALL).is_some_and(|[r, _, b]| b > r),
        "last photo in list view",
    )
    .await;
    let file = dir.join("照片-0640.png");
    fs::write(&file, &red).unwrap();
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| v.act(Action::Refresh, w, cx));
            draw(w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading
        && v.browser.entries(0).len() == N);
    handle.update(cx, |_, w, cx| draw(w, cx)).unwrap();
    wait_for_layout(
        handle,
        cx,
        view,
        |v| last(v, SMALL).is_some_and(|[r, _, b]| r > b),
        "updated photo in list view",
    )
    .await;
    handle
        .update(cx, |_, w, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.browser.single_entry(0).unwrap().path, file);
                v.act(Action::Go(root.join("冬日采风")), w, cx);
                let fields = crate::browser::SearchFields {
                    category: "images".into(),
                    exhaustive: true,
                    ..Default::default()
                };
                v.browser
                    .search_with(0, crate::browser::Search::new(fields).unwrap());
                cx.notify();
            });
            draw(w, cx);
        })
        .unwrap();
    wait_for!(cx, view, |v| !v.browser.tab(0).loading
        && !v.browser.entries(0).is_empty());
    handle.update(cx, |_, w, cx| draw(w, cx)).unwrap();
    wait_for!(cx, view, |v| available(v, PHOTO, SMALL, true)
        && available(v, "湖岸.jpg", SMALL, true));
    assert_eq!(fs::read(file).unwrap(), red);
    let article = root.join("长文.md");
    let contents = (1..=120)
        .map(|n| format!("第 {n} 段，沿着湖岸向北走。\n\n"))
        .collect::<String>();
    fs::write(&article, &contents).unwrap();
    handle
        .update(cx, |_, w, cx| {
            capture("visual-search.png", w, cx);
            view.update(cx, |v, cx| {
                v.act(Action::ClearSearch, w, cx);
                v.preview_file(article.clone(), None, cx);
            });
        })
        .unwrap();
    wait_for!(cx, view, |v| matches!(v.panel, Panel::Document { .. }));
    wait_for_layout(
        handle,
        cx,
        view,
        |v| v.preview_scroll.max_offset().y > px(0.),
        "scrollable Markdown preview",
    )
    .await;
    handle
        .update(cx, |_, w, cx| {
            let position = |cx: &App| view.read(cx).preview_scroll.offset().y;
            key("pagedown", w, cx);
            assert!(position(cx) < px(0.));
            key("end", w, cx);
            assert_eq!(position(cx), -view.read(cx).preview_scroll.max_offset().y);
            key("home", w, cx);
            assert_eq!(position(cx), px(0.));
            key("pagedown", w, cx);
            w.click("toggle-source", cx);
            assert_eq!(position(cx), px(0.));
            key("space", w, cx);
        })
        .unwrap();
    assert_eq!(fs::read_to_string(article).unwrap(), contents);
}
