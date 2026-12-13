//! GPUI's native text service delivers committed text separately from ordinary
//! keys. Only expose the current preedit to it, never the shell's history.
use super::*;
use gpui::{ElementInputHandler, EntityInputHandler, Pixels, Point, UTF16Selection, canvas};
use std::ops::Range;

pub(super) struct Composition {
    view: gpui::WeakEntity<View>,
    marked: String,
    selection: Range<usize>,
}

impl Composition {
    pub(super) fn new(view: &Entity<View>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.on_blur(&view.read(cx).focus_handle(cx), w, |this, w, cx| {
            this.unmark_text(w, cx)
        })
        .detach();
        Self {
            view: view.downgrade(),
            marked: String::new(),
            selection: 0..0,
        }
    }

    fn cursor(&self, cx: &App) -> Option<Bounds<Pixels>> {
        let target = self.view.upgrade()?;
        let view = target.read(cx);
        let style = view.style();
        let text = cx.text_system();
        let font = text.resolve_font(&gpui::font(style.font_family.clone()));
        let width = text.em_advance(font, style.font_size).ok()?;
        let height =
            (text.ascent(font, style.font_size) + text.descent(font, style.font_size).abs()).ceil();
        let (column, row) = view.terminal().with_grid(|grid| grid.cursor());
        Some(Bounds::new(
            point(width * column as f32, height * row as f32),
            size(width, height),
        ))
    }
}

impl Render for Composition {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(view) = self.view.upgrade() else {
            return div();
        };
        let focus = view.read(cx).focus_handle(cx);
        let entity = cx.entity();
        let handler = canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                w.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
            },
        )
        .absolute()
        .size_full();
        let mut area = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(view.clone())
            .child(handler);
        if !self.marked.is_empty()
            && let Some(cursor) = self.cursor(cx)
        {
            let style = view.read(cx).style();
            area = area.child(
                div()
                    .absolute()
                    .top(cursor.origin.y)
                    .left(cursor.origin.x)
                    .line_height(cursor.size.height)
                    .font_family(style.font_family.clone())
                    .text_size(style.font_size)
                    .bg(gpui::rgb(style.palette.background))
                    .text_color(gpui::rgb(style.palette.foreground))
                    .underline()
                    .child(self.marked.clone()),
            );
        }
        area
    }
}

impl EntityInputHandler for Composition {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.marked.encode_utf16().collect::<Vec<_>>();
        String::from_utf16(text.get(range)?).ok()
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.selection.clone(),
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if !self.marked.is_empty() {
            self.marked.clear();
            self.selection = 0..0;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.unmark_text(w, cx);
        if !text.is_empty()
            && let Some(view) = self.view.upgrade()
        {
            view.update(cx, |view, cx| {
                if view.focus_handle(cx).is_focused(w)
                    && view.terminal().exit_report().is_none()
                    && let Err(error) = view.terminal().write(text.as_bytes())
                {
                    cx.emit(TerminalEvent::TransportFailed(std::sync::Arc::new(error)));
                }
            });
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = text.to_owned();
        let end = text.encode_utf16().count();
        self.selection = selection.filter(|r| r.end <= end).unwrap_or(end..end);
        w.invalidate_character_coordinates();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element: Bounds<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let mut cursor = self.cursor(cx)?;
        cursor.origin += element.origin;
        Some(cursor)
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(feature = "ui-smoke")]
impl Dock {
    pub(in crate::ui) fn compose(&self, w: &mut Window, cx: &mut App) {
        let State::Ready { input, .. } = &self.tabs[self.active].state else {
            panic!("terminal input is not ready")
        };
        input.update(cx, |field, cx| {
            field.replace_and_mark_text_in_range(None, "caogao", Some(6..6), w, cx);
            assert_eq!(field.marked_text_range(w, cx), Some(0..6));
            assert_eq!(
                field.text_for_range(0..6, &mut None, w, cx).as_deref(),
                Some("caogao")
            );
            field.replace_text_in_range(Some(0..6), "草稿", w, cx);
            assert!(field.marked_text_range(w, cx).is_none());
        });
    }
}
