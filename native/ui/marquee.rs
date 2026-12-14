//! Keep the rectangle in content coordinates. Only visible cells need a
//! preview, and only mouse-up materializes paths for the browser selection.
use super::*;
use gpui::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle};
use std::ops::Range;

type Position = Point<Pixels>;

struct Cells {
    rows: Range<usize>,
    cols: Range<usize>,
}

impl Cells {
    fn contains(&self, i: usize, columns: usize) -> bool {
        self.rows.contains(&(i / columns)) && self.cols.contains(&(i % columns))
    }

    fn indices(
        &self,
        columns: usize,
        len: usize,
        up: bool,
        left: bool,
    ) -> impl Iterator<Item = usize> {
        let directed = |range: Range<usize>, reverse| {
            range.clone().map(move |i| {
                if reverse {
                    range.start + (range.end - 1 - i)
                } else {
                    i
                }
            })
        };
        let cols = directed(self.cols.clone(), left);
        directed(self.rows.clone(), up)
            .flat_map(move |r| cols.clone().map(move |c| r * columns + c))
            .filter(move |&i| i < len)
    }
}

// Ignore the gutters between tiles, including when the origin is in a gap.
fn intersected(a: Pixels, b: Pixels, stride: Pixels, inset: f32, limit: usize) -> Range<usize> {
    let start = (f32::from(a.min(b) + px(inset)) / f32::from(stride)).floor() as usize;
    let end = (f32::from(a.max(b) - px(inset)) / f32::from(stride)).ceil() as usize;
    start..end.min(limit)
}

pub(super) struct Marquee {
    side: usize,
    version: u64,
    viewport: Bounds<Pixels>,
    columns: usize,
    height: Pixels,
    grid: bool,
    origin: Position,
    start: Position,
    pointer: Position,
    toggle: bool,
    hits: Option<Cells>,
    cancelled: bool,
}

impl Marquee {
    pub(super) fn cancel(&mut self) {
        // Consume the rest of the press so it cannot turn into a file drag.
        self.cancelled = true;
        self.hits = None;
    }

    fn end(&self, scroll: &ScrollHandle) -> Position {
        let b = self.viewport;
        point(
            self.pointer.x.clamp(b.left(), b.right()),
            self.pointer.y.clamp(b.top(), b.bottom()),
        ) - b.origin
            - scroll.offset()
    }

    fn update(&mut self, scroll: &ScrollHandle, len: usize) {
        if self.cancelled || (self.hits.is_none() && (self.pointer - self.origin).magnitude() <= 3.)
        {
            return;
        }
        let end = self.end(scroll);
        let rows = intersected(
            self.start.y,
            end.y,
            self.height,
            if self.grid { 4. } else { 0. },
            len.div_ceil(self.columns),
        );
        let cols = if self.grid {
            intersected(
                self.start.x,
                end.x,
                self.viewport.size.width / self.columns as f32,
                10.,
                self.columns,
            )
        } else {
            0..1
        };
        self.hits = Some(Cells { rows, cols });
    }

    fn overlay(&self, scroll: &ScrollHandle) -> Bounds<Pixels> {
        let start = self.start + self.viewport.origin + scroll.offset();
        let end = self.pointer;
        Bounds::from_corners(
            point(start.x.min(end.x), start.y.min(end.y)),
            point(start.x.max(end.x) + px(1.), start.y.max(end.y) + px(1.)),
        )
        .intersect(&self.viewport)
    }

    fn speed(&self) -> f32 {
        let edge = 32_f32
            .min(f32::from(self.viewport.size.height) / 2.)
            .max(1.);
        let top = f32::from(self.pointer.y - self.viewport.top());
        let bottom = f32::from(self.viewport.bottom() - self.pointer.y);
        let rate = |distance: f32| ((edge - distance) / edge).clamp(0., 1.);
        (rate(top) - rate(bottom)) * 14.
    }
}

impl Files {
    pub(super) fn begin_marquee(
        &mut self,
        side: usize,
        ev: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Name, icon, inline input and reveal controls own their presses.
        if w.default_prevented() || !matches!(self.panel, Panel::None | Panel::Editor(Edit::Filter))
        {
            return;
        }
        let len = self.browser.entries(side).len();
        let columns = self.columns(side, w);
        let state = self.scroll[side].0.borrow();
        let Some(layout) = state.last_item_size.filter(|_| len > 0) else {
            return;
        };
        let scroll = &state.base_handle;
        let viewport = scroll.bounds();
        let height = layout.contents.height / len.div_ceil(columns) as f32;
        if viewport.is_empty()
            || height <= px(0.)
            || ev.position.y < viewport.top()
            || ev.position.y > viewport.bottom()
            || (ev.position.x >= viewport.right() && scroll.max_offset().y > px(0.))
        {
            return;
        }
        let start = ev.position - viewport.origin - scroll.offset();
        drop(state);
        self.focus_pane(side);
        self.focus.focus(w, cx);
        self.restore_offsets[side] = None;
        self.marquee = Some(Marquee {
            side,
            columns,
            height,
            viewport,
            start,
            version: self.browser.row_version(side),
            grid: self.view(side) == View::Grid,
            origin: ev.position,
            pointer: ev.position,
            toggle: if cfg!(target_os = "macos") {
                ev.modifiers.platform
            } else {
                ev.modifiers.control
            },
            hits: None,
            cancelled: false,
        });
        cx.notify();
    }

    pub(super) fn marquee_count(&self, side: usize) -> Option<usize> {
        let m = self.marquee.as_ref().filter(|m| m.side == side)?;
        let cells = m.hits.as_ref()?;
        let len = self.browser.entries(side).len();
        let complete = cells
            .rows
            .end
            .min(len / m.columns)
            .saturating_sub(cells.rows.start);
        let tail = if cells.rows.contains(&(len / m.columns)) {
            cells
                .cols
                .end
                .min(len % m.columns)
                .saturating_sub(cells.cols.start)
        } else {
            0
        };
        Some(complete * cells.cols.len() + tail)
    }

    pub(super) fn marquee_selected(&self, side: usize, i: usize, selected: bool) -> bool {
        if let Some(m) = &self.marquee
            && m.side == side
            && let Some(hits) = &m.hits
        {
            let keep = m.toggle && !self.browser.tab(side).restoring_selection() && selected;
            return keep ^ hits.contains(i, m.columns);
        }
        selected
    }

    // A stationary pointer can still cross items when the list scrolls.
    pub(super) fn refresh_marquee(&mut self) {
        let Some(m) = &mut self.marquee else { return };
        let side = m.side;
        let len = self.browser.entries(side).len();
        let scroll = &self.scroll[side].0.borrow().base_handle;
        if self.browser.row_version(side) != m.version
            || self.browser.active_pane != side
            || scroll.bounds() != m.viewport
            || !matches!(self.panel, Panel::None)
        {
            m.cancel();
        }
        m.update(scroll, len);
    }

    fn finish_marquee(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(m) = &mut self.marquee else { return };
        m.pointer = event.position;
        self.refresh_marquee();
        let m = self.marquee.take().unwrap();
        // On Windows the entire row is clickable. On macOS a single click
        // in the whitespace still clears the selection. Let GPUI route an
        // undragged release to the original row (or the empty list area).
        if !m.cancelled && m.hits.is_none() && (cfg!(windows) || event.click_count == 2) {
            cx.notify();
            return;
        }
        cx.stop_propagation();
        let side = m.side;
        if let Some(hits) = &m.hits {
            let end = m.end(&self.scroll[side].0.borrow().base_handle);
            let len = self.browser.entries(side).len();
            self.browser.select_box(
                side,
                hits.indices(m.columns, len, end.y < m.start.y, end.x < m.start.x),
                m.toggle,
            );
        } else if !m.cancelled {
            self.browser.clear_selection(side);
        }
        cx.notify();
    }

    pub(super) fn marquee_layer(
        &self,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let color = colors(cx).accent;
        let mut rect = None;
        if let Some(m) = &self.marquee
            && m.hits.is_some()
        {
            let scroll = &self.scroll[m.side].0.borrow().base_handle;
            rect = Some(m.overlay(scroll));
            let speed = m.speed();
            if speed != 0. {
                cx.on_next_frame(window, |this, _, cx| {
                    let Some(m) = &mut this.marquee else { return };
                    if m.hits.is_none() {
                        return;
                    }
                    let scroll = &this.scroll[m.side].0.borrow().base_handle;
                    let offset = scroll.offset();
                    let y = (offset.y + px(m.speed())).clamp(-scroll.max_offset().y, px(0.));
                    if y != offset.y {
                        scroll.set_offset(point(offset.x, y));
                        cx.notify();
                    }
                });
            }
        }
        let motion = cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
            if let Some(m) = &mut this.marquee {
                cx.stop_propagation();
                if m.pointer != ev.position {
                    m.pointer = ev.position;
                    cx.notify();
                }
            }
        });
        let release = cx.listener(|this, ev: &MouseUpEvent, _, cx| {
            if ev.button == MouseButton::Left {
                this.finish_marquee(ev, cx);
            }
        });
        // Last painted, first in bubble order. GPUI clears pending row clicks
        // during capture before we consume a box selection, even outside the pane.
        gpui::canvas(
            |_, _, _| (),
            move |_, _, w, _| {
                if let Some(rect) = rect.filter(|r| !r.is_empty()) {
                    w.paint_quad(gpui::quad(
                        rect,
                        px(2.),
                        color.opacity(0.14),
                        px(1.),
                        color.opacity(0.85),
                        gpui::BorderStyle::Solid,
                    ));
                }
                w.on_mouse_event(move |ev: &MouseMoveEvent, phase, w, cx| {
                    if phase.bubble() && ev.pressed_button == Some(MouseButton::Left) {
                        motion(ev, w, cx);
                    }
                });
                w.on_mouse_event(move |ev, phase, w, cx| {
                    if phase.bubble() {
                        release(ev, w, cx);
                    }
                });
            },
        )
        .absolute()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_gaps_and_partial_rows_are_not_files() {
        assert!(intersected(px(95.), px(106.), px(100.), 10., 4).is_empty());
        let cells = Cells {
            rows: intersected(px(490.), px(90.), px(100.), 4., 3),
            cols: intersected(px(315.), px(103.), px(100.), 10., 4),
        };
        assert_eq!(
            cells.indices(4, 10, true, true).collect::<Vec<_>>(),
            [9, 7, 6, 5, 3, 2, 1]
        );
        assert_eq!(
            cells.indices(4, 10, false, false).collect::<Vec<_>>(),
            [1, 2, 3, 5, 6, 7, 9]
        );
        assert!(!cells.contains(4, 4));
    }
}
