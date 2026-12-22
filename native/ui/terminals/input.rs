//! GPUI's native text service delivers committed text separately from ordinary
//! keys. Only expose the current preedit to it, never the shell's history.
use super::*;
use gpui::{EntityInputHandler, Pixels, Point, UTF16Selection};
use std::ops::Range;

impl EntityInputHandler for View {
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
        if self.focus.is_focused(w) && !text.is_empty() {
            self.send(text.as_bytes(), cx);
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
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let mut cursor = self.cursor();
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
        let State::Ready { view, .. } = &self.tabs[self.active].state else {
            panic!("terminal input is not ready")
        };
        view.update(cx, |field, cx| {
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
