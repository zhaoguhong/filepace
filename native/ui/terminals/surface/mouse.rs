use super::*;
use alacritty_terminal::{
    index::Side,
    selection::{Selection, SelectionType},
};
use gpui::{MouseDownEvent, MouseMoveEvent, MouseUpEvent, ScrollDelta, ScrollEvent};
use gpui_terminal::{MouseButton as Button, MouseInput, mouse_to_bytes};

pub(super) enum Drag {
    Select { start: Point<Pixels> },
    Report,
}

fn select(grid: &mut session::Grid, column: usize, row: usize, clicks: usize) {
    let kind = match clicks {
        0 | 1 => SelectionType::Simple,
        2 => SelectionType::Semantic,
        _ => SelectionType::Lines,
    };
    grid.term.selection = Some(Selection::new(kind, grid.point(column, row), Side::Left));
}

fn extend(grid: &mut session::Grid, column: usize, row: usize) {
    let point = grid.point(column, row);
    if let Some(selection) = &mut grid.term.selection {
        selection.update(point, Side::Right);
        // The left/right sides must swap when the pointer crosses the anchor.
        selection.include_all();
    }
}

impl View {
    fn cell_at(&self, position: Point<Pixels>) -> (usize, usize) {
        let offset = position - self.origin;
        let size = self.session.with_grid(|g| g.size());
        (
            ((offset.x / self.cell.width) as usize).min(size.columns - 1),
            ((offset.y / self.cell.height) as usize).min(size.rows - 1),
        )
    }

    fn report_mouse(
        &self,
        position: Point<Pixels>,
        button: Button,
        pressed: bool,
        cx: &mut Context<Self>,
    ) {
        let (column, row) = self.cell_at(position);
        if let Some(bytes) = mouse_to_bytes(
            MouseInput {
                column,
                row,
                button,
                pressed,
            },
            true,
        ) {
            self.report(self.session.write(&bytes), cx);
        }
    }

    fn reporting(&self) -> bool {
        self.session.exit_report().is_none() && self.session.with_grid(|g| g.mouse_reporting())
    }

    pub(super) fn press(&mut self, event: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(w, cx);
        if !event.modifiers.shift && self.reporting() {
            self.drag = Some(Drag::Report);
            self.report_mouse(event.position, Button::Left, true, cx);
        } else {
            self.drag = Some(Drag::Select {
                start: event.position,
            });
            let (column, row) = self.cell_at(event.position);
            self.session
                .with_grid(|g| select(g, column, row, event.click_count));
            cx.notify();
        }
    }

    fn drag_to(&self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(Drag::Select { start }) = self.drag {
            let (column, row) = self.cell_at(position);
            self.session.with_grid(|g| {
                if position != start {
                    extend(g, column, row);
                } else if let Some(selection) = &g.term.selection {
                    // Returning to the press point cancels a drag.
                    g.term.selection = Some(Selection::new(
                        selection.ty,
                        g.point(column, row),
                        Side::Left,
                    ));
                }
            });
            cx.notify();
        }
    }

    pub(super) fn motion(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.dragging() {
            self.drag_to(event.position, cx);
        }
    }

    pub(super) fn release(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.drag, Some(Drag::Report)) && self.reporting() {
            self.report_mouse(event.position, Button::Left, false, cx);
        } else {
            self.drag_to(event.position, cx);
        }
        self.drag = None;
    }

    pub(super) fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let lines = match event.delta {
            ScrollDelta::Lines(delta) => delta.y,
            ScrollDelta::Pixels(delta) => delta.y / self.cell.height,
        };
        if lines == 0. {
            return;
        }
        if !event.modifiers.shift && self.reporting() {
            let button = if lines > 0. {
                Button::WheelUp
            } else {
                Button::WheelDown
            };
            self.report_mouse(event.position, button, true, cx);
            return;
        }
        if lines.signum() != self.remainder.signum() {
            self.remainder = 0.;
        }
        self.remainder += lines;
        let rows = self.remainder as i32;
        if rows != 0 {
            self.remainder -= rows as f32;
            self.session
                .with_grid(|g| g.term.scroll_display(Scroll::Delta(rows)));
            cx.notify();
        }
    }
}

#[test]
fn selection_includes_both_ends_across_wraps_and_scrollback() {
    let mut grid = session::Grid::new(async_channel::bounded(1).0);
    grid.term.resize(gpui_terminal::GridSize {
        columns: 6,
        rows: 3,
    });
    grid.feed("a草稿bc\r\nend\r\nnext".as_bytes());
    grid.term.scroll_display(Scroll::Delta(1));
    select(&mut grid, 0, 1, 1);
    assert!(grid.term.selection_to_string().is_none());
    extend(&mut grid, 1, 0);
    assert_eq!(grid.term.selection_to_string().as_deref(), Some("草稿bc"));
    extend(&mut grid, 2, 2);
    assert_eq!(grid.term.selection_to_string().as_deref(), Some("c\nend"));
    extend(&mut grid, 5, 0);
    assert_eq!(grid.term.selection_to_string().as_deref(), Some("bc"));
}
