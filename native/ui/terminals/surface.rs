//! GPUI surface for the active shell. Handle shortcuts before encoding keys
//! for the PTY, since Ctrl+C depends on the selection at that instant.
mod mouse;
mod rows;
#[cfg(test)]
mod tests;

use super::*;
use alacritty_terminal::{grid::Scroll, term::TermMode};
use gpui::{
    ElementInputHandler, EntityInputHandler, Keystroke, OperatingSystem, Pixels, Point, Size,
    canvas,
};
use gpui_terminal::{GridSize, KeyInput, TerminalStyle, key_to_bytes, paste_payload};

pub(super) struct View {
    pub(super) session: session::Session,
    pub(super) style: TerminalStyle,
    pub(super) focus: FocusHandle,
    pub(super) marked: String,
    pub(super) selection: std::ops::Range<usize>,
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    drag: Option<mouse::Drag>,
    remainder: f32,
    _keys: gpui::Subscription,
    _updates: gpui::Task<()>,
}

impl gpui::EventEmitter<TerminalEvent> for View {}

impl Focusable for View {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn measure(style: &TerminalStyle, cx: &App) -> Size<Pixels> {
    let text = cx.text_system();
    let font = text.resolve_font(&gpui::font(style.font_family.clone()));
    let width = text.em_advance(font, style.font_size).unwrap_or(px(8.));
    let height = text.ascent(font, style.font_size) + text.descent(font, style.font_size).abs();
    size(width.max(px(1.)), height.ceil().max(px(1.)))
}

impl View {
    pub(super) fn new(
        session: session::Session,
        style: TerminalStyle,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_blur(&focus, w, |this, w, cx| {
            this.drag = None;
            this.unmark_text(w, cx);
        })
        .detach();
        let target = cx.weak_entity();
        let focused = focus.clone();
        let keys = cx.intercept_keystrokes(move |event, w, cx| {
            if focused.is_focused(w) {
                let _ = target.update(cx, |view, cx| view.key(&event.keystroke, cx));
            }
        });
        let changed = session.changed.clone();
        let updates = cx.spawn(async move |this, cx| {
            while changed.recv().await.is_ok() {
                let exited = this.update(cx, |view, cx| {
                    cx.notify();
                    if let Some(exit) = view.session.exit_report() {
                        cx.emit(TerminalEvent::Exited(exit));
                        return true;
                    }
                    false
                });
                if !matches!(exited, Ok(false)) {
                    break;
                }
            }
        });
        Self {
            cell: measure(&style, cx),
            style,
            session,
            focus,
            marked: String::new(),
            selection: 0..0,
            origin: Point::default(),
            drag: None,
            remainder: 0.,
            _keys: keys,
            _updates: updates,
        }
    }

    pub(super) fn set_style(&mut self, style: TerminalStyle, cx: &mut Context<Self>) {
        self.cell = measure(&style, cx);
        self.style = style;
        cx.notify();
    }

    pub(super) fn cursor(&self) -> Bounds<Pixels> {
        let cursor = self.session.with_grid(|g| g.term.grid().cursor.point);
        Bounds::new(
            point(
                self.cell.width * cursor.column.0 as f32,
                self.cell.height * cursor.line.0 as f32,
            ),
            self.cell,
        )
    }

    fn fit(&mut self, bounds: Bounds<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        self.origin = bounds.origin;
        let size = GridSize {
            columns: ((bounds.size.width / self.cell.width) as usize).max(2),
            rows: ((bounds.size.height / self.cell.height) as usize).max(1),
        };
        if self.session.with_grid(|g| g.size()) != size {
            self.report(self.session.resize(size), cx);
            w.defer(cx, |w, _| w.refresh());
        }
    }

    fn report(&self, result: gpui_terminal::Result<()>, cx: &mut Context<Self>) {
        if let Err(error) = result {
            cx.emit(TerminalEvent::TransportFailed(Arc::new(error)));
        }
    }

    pub(super) fn send(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if self.session.exit_report().is_some() {
            return;
        }
        let redraw = self.session.with_grid(|g| {
            let cleared = g.term.selection.take().is_some();
            if g.term.grid().display_offset() == 0 {
                return cleared;
            }
            g.term.scroll_display(Scroll::Bottom);
            true
        });
        self.report(self.session.write(bytes), cx);
        if redraw {
            cx.notify();
        }
    }

    fn key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let m = key.modifiers;
        match shortcut(key, cx.platform_info().os) {
            Some(Shortcut::Copy) => {
                self.copy_selection(cx);
            }
            Some(Shortcut::Paste) => self.paste_clipboard(cx),
            Some(Shortcut::CopyOrInterrupt) if self.copy_selection(cx) => {}
            _ if m.platform || self.session.exit_report().is_some() => return,
            _ => {
                let input = KeyInput {
                    key: &key.key,
                    key_char: key.key_char.as_deref(),
                    control: m.control,
                    alt: m.alt,
                    shift: m.shift,
                };
                let Some(bytes) = key_to_bytes(input) else {
                    return;
                };
                self.send(&bytes, cx);
            }
        }
        cx.stop_propagation();
    }

    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.session.with_grid(|g| {
            let text = g.term.selection_to_string().filter(|s| !s.is_empty())?;
            // A second Ctrl+C should interrupt even if the prompt hasn't changed.
            if cx.platform_info().os == OperatingSystem::Windows {
                g.term.selection = None;
            }
            Some(text)
        });
        let Some(text) = text else { return false };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        cx.notify();
        true
    }

    pub(super) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if self.session.exit_report().is_some() {
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let bracketed = self
            .session
            .with_grid(|g| g.term.mode().contains(TermMode::BRACKETED_PASTE));
        if let Some(payload) = paste_payload(&text, bracketed) {
            self.send(payload.as_bytes(), cx);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Shortcut {
    Copy,
    CopyOrInterrupt,
    Paste,
}

fn shortcut(key: &Keystroke, os: OperatingSystem) -> Option<Shortcut> {
    let m = key.modifiers;
    if m.alt || m.function {
        return None;
    }
    let windows = match os {
        OperatingSystem::Windows if m.control && !m.platform => true,
        OperatingSystem::Mac if m.platform && !m.control => false,
        _ => return None,
    };
    match key.key.as_str() {
        "c" | "C" if windows && !m.shift => Some(Shortcut::CopyOrInterrupt),
        "c" | "C" => Some(Shortcut::Copy),
        "v" | "V" => Some(Shortcut::Paste),
        _ => None,
    }
}

impl Render for View {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        let target = cx.weak_entity();
        let input = cx.entity();
        let handler = canvas(
            move |bounds, w, cx| {
                let _ = target.update(cx, |view, cx| view.fit(bounds, w, cx));
            },
            move |bounds, _, w, cx| {
                w.handle_input(&focus, ElementInputHandler::new(bounds, input), cx);
            },
        )
        .absolute()
        .size_full();
        let style = &self.style;
        let rows = self
            .session
            .with_grid(|g| rows::render(g, &style.palette, self.cell));
        let mut area = col()
            .id("terminal-grid")
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .line_height(self.cell.height)
            .font_family(style.font_family.clone())
            .text_size(style.font_size)
            .bg(gpui::rgb(style.palette.background))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::motion))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .on_scroll(cx.listener(Self::scroll))
            .child(handler)
            .children(rows);
        if !self.marked.is_empty() {
            let cursor = self.cursor();
            area = area.child(
                div()
                    .absolute()
                    .top(cursor.origin.y)
                    .left(cursor.origin.x)
                    .bg(gpui::rgb(style.palette.background))
                    .text_color(gpui::rgb(style.palette.foreground))
                    .underline()
                    .child(self.marked.clone()),
            );
        }
        area.test_support()
    }
}
