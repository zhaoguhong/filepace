//! All file views share a viewport-driven queue. No directory scan or file IO
//! runs on the render thread. A refreshed entry gets a new Arc even if its
//! path, size and timestamp did not change.
use super::*;
use crate::{
    browser::Entry,
    file_kind::Kind,
    preview::{self, INSPECTOR, SMALL, TILE},
};
use gpui::{Div, FontWeight, RenderImage, rgb};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Weak},
};

const LIMIT: usize = 512;
const BYTES: usize = 24 * 1024 * 1024;
const WORKERS: usize = 4;
const PROVIDERS: usize = 2;

#[derive(Clone, Copy)]
pub(super) enum ArtSize {
    Compact,
    Row,
    Column,
    Grid(GridSize),
    Inspector(f32),
}

impl GridSize {
    fn art(self) -> (preview::Bounds, f32, f32) {
        match self {
            Self::Small => (TILE, 76., 54.),
            Self::Medium => (TILE, 102., 74.),
            Self::Large => (preview::LARGE_TILE, 162., 118.),
        }
    }

    pub(super) fn width(self) -> f32 {
        self.art().1 + 32.
    }
    pub(super) fn height(self, search: bool) -> f32 {
        self.art().2 + if search { 64. } else { 40. }
    }
    pub(super) fn step(self, delta: i8) -> Self {
        match (self, delta.signum()) {
            (Self::Small | Self::Medium, -1) => Self::Small,
            (Self::Large | Self::Medium, 1) => Self::Large,
            _ => Self::Medium,
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct Key {
    id: usize,
    index: usize,
    bounds: preview::Bounds,
    content: bool,
}

impl Key {
    // Reserve the largest possible decoded buffer, including failed lookups.
    fn bytes(self) -> usize {
        (self.bounds.0 * self.bounds.1 * 4) as usize
    }
}

#[derive(Clone)]
struct Picture {
    image: Arc<RenderImage>,
    branded: bool,
    content: bool,
}

struct Request {
    key: Key,
    path: PathBuf,
    owner: Weak<dyn std::any::Any>,
    provider: bool,
}

struct Ready {
    // Keep the allocation's identity unique while this result is cached.
    _owner: Weak<dyn std::any::Any>,
    picture: Option<Picture>,
    touched: u64,
}

#[derive(Default)]
pub(super) struct Thumbnails {
    visible: HashSet<Key>,
    reserved: usize,
    frame: u64,
    queue: VecDeque<Request>,
    busy: HashMap<Key, bool>,
    ready: HashMap<Key, Ready>,
    bytes: usize,
    repaint: bool,
    enabled: bool,
}

impl Thumbnails {
    pub(super) fn begin(&mut self, enabled: bool, cx: &mut App) {
        if enabled != self.enabled {
            self.clear(cx);
            self.enabled = enabled;
        }
        self.reset();
    }

    fn reset(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        self.visible.clear();
        self.reserved = 0;
        self.queue.clear();
    }

    pub(super) fn clear(&mut self, cx: &mut App) {
        self.reset();
        for (_, hit) in self.ready.drain() {
            if let Some(picture) = hit.picture {
                cx.drop_image(picture.image, None);
            }
        }
        self.bytes = 0;
    }

    fn request(
        &mut self,
        entry: &Arc<Entry>,
        bounds: preview::Bounds,
        kind: Kind,
    ) -> Option<Picture> {
        self.lookup(
            entry,
            0,
            &entry.path,
            bounds,
            kind,
            !entry.is_dir && entry.size > 0,
        )
    }

    // Report rows share a token and differ by stable source index. The
    // browser already has one immutable allocation per file. Neither case
    // keeps thousands of paths alive just to show a few thumbnails.
    fn lookup<T: 'static>(
        &mut self,
        owner: &Arc<T>,
        index: usize,
        path: &Path,
        bounds: preview::Bounds,
        kind: Kind,
        file: bool,
    ) -> Option<Picture> {
        let content = self.enabled
            && file
            && (matches!(kind, Kind::Picture | Kind::Pdf)
                || bounds != SMALL
                    && kind.has_cover()
                    && (!matches!(kind, Kind::Word | Kind::Spreadsheet | Kind::Slides)
                        || bounds == INSPECTOR));
        let mut key = Key {
            id: Arc::as_ptr(owner) as usize,
            index,
            bounds,
            content,
        };
        if !self.visible.contains(&key) {
            if self.visible.len() >= LIMIT {
                return None;
            }
            // On an exceptionally large display, trade resolution for
            // coverage. Reserve enough for every remaining slot to have
            // at least a list-size rendition rather than permanent blanks.
            let remaining = (LIMIT - self.visible.len() - 1) * (SMALL.0 * SMALL.1 * 4) as usize;
            if self.reserved + key.bytes() + remaining > BYTES {
                key.bounds = SMALL;
                if self.visible.contains(&key) {
                    return self.ready.get(&key).and_then(|hit| hit.picture.clone());
                }
            }
            self.visible.insert(key);
            self.reserved += key.bytes();
            if !self.busy.contains_key(&key) && !self.ready.contains_key(&key) {
                let job = Request {
                    key,
                    path: path.to_owned(),
                    owner: Arc::<T>::downgrade(owner),
                    provider: content && kind.has_cover(),
                };
                if bounds == INSPECTOR && !job.provider {
                    self.queue.push_front(job);
                } else {
                    self.queue.push_back(job);
                }
            }
        }
        if let Some(hit) = self.ready.get_mut(&key) {
            hit.touched = self.frame;
            return hit.picture.clone();
        }
        // During view changes, keep the same file visible while its
        // higher-resolution rendition is being prepared.
        [INSPECTOR, preview::LARGE_TILE, TILE, SMALL]
            .into_iter()
            .filter(|b| *b != bounds)
            .find_map(|b| {
                let cached = self
                    .ready
                    .get(&Key { bounds: b, ..key })?
                    .picture
                    .as_ref()?;
                Some(cached.clone())
            })
    }

    fn next(&mut self) -> Option<Request> {
        if self.busy.len() >= WORKERS {
            return None;
        }
        // A slow Quick Look extension should never block all the photos and icons.
        let allow = self.busy.values().filter(|&&provider| provider).count() < PROVIDERS;
        loop {
            let i = self.queue.iter().position(|job| allow || !job.provider)?;
            let job = self.queue.remove(i)?;
            if job.owner.strong_count() > 0 {
                self.busy.insert(job.key, job.provider);
                return Some(job);
            }
        }
    }

    fn accept(
        &mut self,
        key: Key,
        owner: Weak<dyn std::any::Any>,
        picture: Option<Picture>,
    ) -> Vec<Arc<RenderImage>> {
        self.busy.remove(&key);
        let mut retired = Vec::new();
        if !self.visible.contains(&key) {
            return retired;
        }
        while self.ready.len() >= LIMIT || self.bytes + key.bytes() > BYTES {
            let Some(old) = self
                .ready
                .iter()
                .filter(|(k, _)| !self.visible.contains(k))
                .min_by_key(|(_, v)| v.touched)
                .map(|(k, _)| *k)
            else {
                return retired;
            };
            if let Some(p) = self.ready.remove(&old).and_then(|r| r.picture) {
                retired.push(p.image);
            }
            self.bytes -= old.bytes();
        }
        self.bytes += key.bytes();
        self.ready.insert(
            key,
            Ready {
                _owner: owner,
                picture,
                touched: self.frame,
            },
        );
        retired
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn idle(&self) -> bool {
        self.queue.is_empty() && self.busy.is_empty()
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn count(&self) -> usize {
        self.visible
            .iter()
            .filter(|k| {
                self.ready
                    .get(k)
                    .is_some_and(|r| r.picture.as_ref().is_some_and(|p| p.content))
            })
            .count()
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn sample(&self, entry: &Arc<Entry>, bounds: preview::Bounds) -> Option<[u8; 3]> {
        let key = Key {
            id: Arc::as_ptr(entry) as usize,
            index: 0,
            bounds,
            content: true,
        };
        if !self.visible.contains(&key) {
            return None;
        }
        let picture = self.ready.get(&key)?.picture.as_ref()?;
        if !picture.content {
            return None;
        }
        let pixel = picture.image.as_bytes(0)?;
        Some([pixel[2], pixel[1], pixel[0]])
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn has(&self, entry: &Arc<Entry>, bounds: preview::Bounds, content: bool) -> bool {
        self.visible.iter().any(|k| {
            k.id == Arc::as_ptr(entry) as usize
                && k.bounds == bounds
                && self
                    .ready
                    .get(k)
                    .is_some_and(|r| r.picture.as_ref().is_some_and(|p| p.content == content))
        })
    }
}

impl Files {
    fn load_thumbnail(&self, cx: &Context<Self>) {
        let Some(Request {
            key, path, owner, ..
        }) = self.thumbnails.borrow_mut().next()
        else {
            return;
        };
        let task = cx.background_executor().spawn(async move {
            preview::artwork(&path, key.bounds, key.content).map(|art| Picture {
                branded: !art.content && has_color(&art.page.pixels),
                image: art.page.into_image(),
                content: art.content,
            })
        });
        cx.spawn(async move |this, cx| {
            let picture = task.await;
            let mut repaint = false;
            let _ = this.update(cx, |this, cx| {
                let state = this.thumbnails.get_mut();
                repaint = picture.is_some() && state.visible.contains(&key) && !state.repaint;
                state.repaint |= repaint;
                for old in state.accept(key, owner, picture) {
                    cx.drop_image(old, None);
                }
                this.load_thumbnail(cx);
            });
            if repaint {
                // Batch completions from a whole screen of small files.
                cx.background_executor()
                    .timer(Duration::from_millis(12))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.thumbnails.get_mut().repaint = false;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn item_art(&self, item: &Arc<Entry>, size: ArtSize, cx: &Context<Self>) -> Div {
        let p = colors(cx);
        let kind = Kind::for_path(&item.path, item.is_dir);
        let (bounds, w, h) = match size {
            ArtSize::Compact => (SMALL, 20., 20.),
            ArtSize::Row => (SMALL, 24., 24.),
            ArtSize::Column => (SMALL, 20., 20.),
            ArtSize::Grid(size) => size.art(),
            ArtSize::Inspector(width) => (INSPECTOR, width, width * 0.72),
        };
        let picture =
            if item.cloud.is_some() || item.is_link || (kind == Kind::Folder && p.themed_folders) {
                None
            } else {
                let result = self.thumbnails.borrow_mut().request(item, bounds, kind);
                self.load_thumbnail(cx);
                result
            };
        Self::paint_art(&item.path, kind, picture, (bounds, w, h), p)
    }

    pub(super) fn result_art(
        &self,
        owner: &Arc<()>,
        index: usize,
        path: &Path,
        cx: &Context<Self>,
    ) -> Div {
        let kind = Kind::for_path(path, false);
        let picture = self
            .thumbnails
            .borrow_mut()
            .lookup(owner, index, path, SMALL, kind, true);
        self.load_thumbnail(cx);
        Self::paint_art(path, kind, picture, (SMALL, 30., 30.), colors(cx))
    }

    fn paint_art(
        path: &Path,
        kind: Kind,
        picture: Option<Picture>,
        (bounds, w, h): (preview::Bounds, f32, f32),
        p: Palette,
    ) -> Div {
        let large = bounds != SMALL;
        let frame = row()
            .relative()
            .flex_shrink_0()
            .justify_center()
            .w(px(w))
            .h(px(h));
        let native = picture.as_ref().is_some_and(|art| !art.content);
        let media = picture.as_ref().is_some_and(|a| a.content)
            && matches!(kind, Kind::Video | Kind::Audio);
        let branded = picture.as_ref().is_some_and(|art| art.branded);
        let frame = if let Some(art) = picture {
            frame.child(
                gpui::img(art.image)
                    .object_fit(gpui::ObjectFit::Contain)
                    .w(px(if art.content { w } else { h }))
                    .h(px(h))
                    .when(
                        art.content && matches!(kind, Kind::Picture | Kind::Video),
                        |el| el.rounded(px(if large { 4. } else { 2. })),
                    ),
            )
        } else if kind == Kind::Folder {
            frame.child(folder(h * 0.86, p))
        } else {
            let (symbol, tint) = file_icon(path, kind == Kind::Application, p);
            frame.child(icon(symbol, h * 0.77, tint))
        };
        if media && large {
            return frame.child(
                row()
                    .absolute()
                    .bottom(px(4.))
                    .right(px(5.))
                    .justify_center()
                    .size(px(20.))
                    .rounded_full()
                    .bg(gpui::rgba(0x0c1323c9))
                    .child(icon(
                        if kind == Kind::Video { "play" } else { "music" },
                        12.,
                        rgb(0xffffff).into(),
                    )),
            );
        }
        // Retain a format cue when the OS provides the same white sheet for
        // several document types, or a cover hides the association entirely.
        if (branded && matches!(kind, Kind::Word | Kind::Spreadsheet | Kind::Slides))
            || (native && kind == Kind::Archive)
        {
            return frame;
        }
        let Some((label, color)) = kind_mark(kind, path) else {
            return frame;
        };
        let small_label = match kind {
            Kind::Pdf => "PDF",
            Kind::Markdown => "MD",
            Kind::Table => label,
            Kind::Code if !branded && label.len() <= 3 => label,
            Kind::Word if label == "DOC" => "W",
            Kind::Spreadsheet if label == "XLS" => "X",
            Kind::Slides if label == "PPT" => "P",
            _ if !large => return frame,
            _ => label,
        };
        frame.child(
            div()
                .absolute()
                .bottom(px(if large { 1. } else { 0. }))
                .right(px(if large { 13. } else { -1. }))
                .px(px(if large { 4. } else { 2. }))
                .rounded(px(if large { 3. } else { 2. }))
                .text_size(px(if large {
                    10.
                } else if small_label.len() > 1 {
                    6.5
                } else {
                    8.
                }))
                .line_height(px(if large { 15. } else { 10. }))
                .font_weight(FontWeight::BOLD)
                .bg(rgb(color))
                .text_color(rgb(0xffffff))
                .child(if large { label } else { small_label }),
        )
    }
}

// Finder/Explorer may provide an association icon or a generic sheet.
// A monochrome sheet benefits from a small W/X/P cue. A colored Office
// icon already carries its own mark.
fn has_color(pixels: &image::RgbaImage) -> bool {
    let min = ((pixels.width() * pixels.height()) / 60).max(1) as usize;
    pixels
        .pixels()
        .filter(|p| {
            let [r, g, b, a] = p.0;
            a > 160 && r.max(g).max(b) - r.min(g).min(b) > 65
        })
        .take(min)
        .count()
        >= min
}

fn kind_mark(kind: Kind, path: &Path) -> Option<(&'static str, u32)> {
    let ext = || crate::file_kind::extension(path);
    Some(match kind {
        Kind::Pdf => ("PDF", 0xcd3534),
        Kind::Word if ext().starts_with("doc") => ("DOC", 0x245db4),
        Kind::Spreadsheet if ext().starts_with("xls") => ("XLS", 0x167049),
        Kind::Slides if ext().starts_with("pp") => ("PPT", 0xc14525),
        Kind::Markdown => ("MD", 0x375877),
        Kind::Table if ext() == "csv" => ("CSV", 0x167866),
        Kind::Table => ("TSV", 0x167866),
        Kind::Text if ext() == "txt" => ("TXT", 0x596577),
        Kind::Code => match ext().as_str() {
            "json" | "jsonc" | "jsonl" => ("JSON", 0x92621a),
            "py" => ("PY", 0x306d9c),
            "ts" | "tsx" => ("TS", 0x285cbb),
            "js" | "jsx" => ("JS", 0x836000),
            "rs" => ("RS", 0x944327),
            "swift" => ("SWIFT", 0xb63c29),
            "css" | "scss" => ("CSS", 0x6052a4),
            "htm" | "html" => ("HTML", 0xb53c26),
            "sql" => ("SQL", 0x177676),
            "yml" | "yaml" => ("YAML", 0x7360a9),
            "toml" => ("TOML", 0x825048),
            "xml" => ("XML", 0x246878),
            _ => return None,
        },
        Kind::Archive if ext() == "zip" => ("ZIP", 0x986419),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Instant};

    fn fixtures(count: usize) -> Vec<Arc<Entry>> {
        let root = tempfile::tempdir().unwrap();
        for i in 0..count {
            fs::write(root.path().join(format!("{i}.png")), b"fixture").unwrap();
        }
        let mut browser = Browser::new(root.path().into());
        let start = Instant::now();
        while browser.tab(0).loading {
            assert!(start.elapsed() < Duration::from_secs(5));
            browser.poll();
            std::thread::sleep(Duration::from_millis(3));
        }
        browser.entries(0).to_vec()
    }

    #[test]
    fn scrolled_away_results_are_discarded_and_the_cache_stays_bounded() {
        let entries = fixtures(LIMIT + 5);
        let mut cache = Thumbnails {
            enabled: true,
            ..Default::default()
        };
        cache.request(&entries[0], SMALL, Kind::Picture);
        let old = cache.next().unwrap();
        assert!(cache.next().is_none());
        cache.reset();
        cache.accept(old.key, old.owner, None);
        assert!(cache.ready.is_empty());
        for item in &entries {
            cache.reset();
            cache.request(item, SMALL, Kind::Picture);
            let pending = cache.next().unwrap();
            assert_eq!(pending.path, item.path);
            cache.accept(pending.key, pending.owner, None);
            cache.request(item, SMALL, Kind::Picture);
            assert!(cache.next().is_none());
        }
        assert_eq!(cache.ready.len(), LIMIT);
        cache.reset();
        cache.request(&entries[0], SMALL, Kind::Picture);
        assert!(cache.next().is_some());
        let mut tiles = Thumbnails::default();
        for item in &entries {
            tiles.reset();
            tiles.request(item, TILE, Kind::Picture);
            let job = tiles.next().unwrap();
            tiles.accept(job.key, job.owner, None);
            assert!(tiles.bytes <= BYTES);
        }
        assert_eq!(tiles.ready.len(), BYTES / (TILE.0 * TILE.1 * 4) as usize);
    }

    #[test]
    fn a_large_viewport_keeps_all_visible_rows_and_does_not_reuse_report_indices() {
        let mut cache = Thumbnails {
            enabled: true,
            ..Default::default()
        };
        let owner = Arc::new(());
        let image = Path::new("one.png");
        for i in 0..LIMIT {
            cache.lookup(&owner, i, image, preview::LARGE_TILE, Kind::Picture, true);
        }
        assert_eq!(cache.queue.len(), LIMIT);
        assert!(cache.reserved <= BYTES);
        assert!(cache.queue.back().unwrap().key.bounds == SMALL);
        while let Some(job) = cache.next() {
            cache.accept(job.key, job.owner, None);
        }
        assert_eq!(cache.ready.len(), LIMIT);
        cache.reset();
        let updated = Arc::new(());
        cache.lookup(&updated, 0, image, preview::LARGE_TILE, Kind::Picture, true);
        assert!(cache.next().is_some());
    }

    #[test]
    fn content_is_separate_from_icons_and_slow_providers_leave_room_for_photos() {
        let entries = fixtures(6);
        let mut cache = Thumbnails {
            enabled: true,
            ..Default::default()
        };
        for entry in entries.iter().take(4) {
            cache.request(entry, TILE, Kind::Video);
        }
        for _ in 0..PROVIDERS {
            assert!(cache.next().is_some());
        }
        assert!(cache.next().is_none());
        cache.request(&entries[4], SMALL, Kind::Picture);
        let small = cache.next().unwrap();
        assert!(small.key.content && small.path == entries[4].path);
        cache.request(&entries[4], TILE, Kind::Picture);
        let tile = cache.next().unwrap();
        assert_ne!(tile.key, small.key);
        assert_eq!(cache.busy.len(), WORKERS);
        cache.reset();
        cache.enabled = false;
        cache.request(&entries[4], TILE, Kind::Picture);
        cache.accept(tile.key, tile.owner, None);
        assert!(cache.ready.is_empty());
        let icon = cache.next().unwrap();
        assert!(!icon.key.content);
    }
}
