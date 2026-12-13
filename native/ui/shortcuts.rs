//! Dispatch file commands only after the active editor, overlay and native
//! dragging controls have had a chance to handle the keystroke.
use super::*;

fn primary_modifier(m: gpui::Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        m.platform && !m.control
    } else {
        m.control && !m.platform
    }
}

fn zoom_delta(key: &str) -> Option<i8> {
    match key {
        "+" | "=" => Some(1),
        "-" => Some(-1),
        "0" => Some(0),
        _ => None,
    }
}

impl Files {
    fn panel_key(
        &mut self,
        k: &str,
        m: gpui::Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unmodified = !m.alt && !m.platform && !m.control && !m.shift;
        if k == "escape" {
            self.cancel_overlay(window, cx);
            return;
        }
        if matches!(
            self.panel,
            Panel::Image { .. }
                | Panel::Document { .. }
                | Panel::Report { .. }
                | Panel::Archive(..)
        ) && matches!(self.preview_source, Some((_, Some(_))))
            && m == gpui::Modifiers::default()
            && (matches!(k, "up" | "down")
                || (matches!(k, "left" | "right")
                    && !matches!(self.panel, Panel::Image { total, .. } if total > 1)))
        {
            self.step_preview(matches!(k, "down" | "right"), window, cx);
            return;
        }
        if matches!(
            self.panel,
            Panel::Document { .. } | Panel::Settings(SettingsPage::License)
        ) && unmodified
            && matches!(k, "home" | "end" | "pageup" | "pagedown")
        {
            let offset = self.preview_scroll.offset();
            let end = -self.preview_scroll.max_offset().y;
            let step = (self.preview_scroll.bounds().size.height - px(30.)).max(px(30.));
            let y = match k {
                "home" => px(0.),
                "end" => end,
                "pageup" => (offset.y + step).min(px(0.)),
                _ => (offset.y - step).max(end),
            };
            self.preview_scroll.set_offset(point(offset.x, y));
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if matches!(&self.panel, Panel::Image { .. })
            && !m.alt
            && !m.function
            && primary_modifier(m)
            && let Some(delta) = zoom_delta(k)
        {
            self.zoom_preview(delta, window, cx);
            cx.stop_propagation();
            return;
        }
        if let Panel::Image {
            page,
            total,
            pending,
            ..
        } = &self.panel
            && unmodified
        {
            let page = pending.unwrap_or(*page);
            let target = match k {
                "left" | "pageup" if page > 1 => Some(page - 1),
                "right" | "pagedown" if page < *total => Some(page + 1),
                "home" if page > 1 => Some(1),
                "end" if page < *total => Some(*total),
                _ => None,
            };
            if let Some(next) = target {
                self.show_page(next, cx);
                cx.stop_propagation();
                return;
            }
        }
        if k == "space"
            && unmodified
            && matches!(
                self.panel,
                Panel::Report { .. }
                    | Panel::Document { .. }
                    | Panel::Image { .. }
                    | Panel::Archive(..)
                    | Panel::Loading(..)
            )
        {
            self.cancel_overlay(window, cx);
        }
    }

    fn type_select(&mut self, key: &str, w: &Window, cx: &mut Context<Self>) {
        let side = self.browser.active_pane;
        let version = self.browser.row_version(side);
        let now = std::time::Instant::now();
        let mut prefix = match self.prefix.take() {
            Some((s, v, t, text))
                if side == s
                    && v == version
                    && now.duration_since(t) < Duration::from_millis(850) =>
            {
                text
            }
            _ => String::new(),
        };
        let letter = key.to_lowercase();
        let entries = self.browser.entries(side);
        if entries.is_empty() {
            return;
        }
        let start = self.browser.lead(side).unwrap_or(0);
        let find = |text: &str, skip: usize| {
            (skip..entries.len() + skip)
                .map(|i| (start + i) % entries.len())
                .find(|&i| entries[i].starts_with(text))
        };
        prefix.push_str(&letter);
        let hit = find(&prefix, 0).or_else(|| {
            prefix = letter;
            find(&prefix, 1)
        });
        if let Some(index) = hit {
            self.browser.select(side, index, false, false);
            self.restore_offsets[side] = None;
            self.scroll[side].scroll_to_item(index / self.grid_columns(w), ScrollStrategy::Nearest);
            self.prefix = Some((side, version, now, prefix));
            cx.notify();
        }
    }

    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use Action::*;
        if self.sidebar_popup_target(window, cx).is_some() {
            return;
        }
        let k = event.keystroke.key.as_str();
        #[cfg(windows)]
        if k == "escape" && crate::windows_drag::cancel_pending() {
            return;
        }
        if k == "escape" && cx.stop_active_drag(window) {
            self.update_drag_hover(window, cx);
            cx.notify();
            return;
        }
        if self.hover_drag.is_some() && cx.has_active_drag() {
            return;
        }
        let m = event.keystroke.modifiers;
        let s = self.browser.active_pane;
        if !matches!(self.panel, Panel::None) {
            self.panel_key(k, m, window, cx);
            return;
        }
        if !event.is_held
            && m.control
            && !m.alt
            && !m.shift
            && !m.platform
            && k == "`"
            && !self.chat.has_focus(window, cx)
        {
            self.act(ToggleTerminal, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.terminals.maximized() || self.terminals.has_focus(window) {
            // TerminalView handles PTY input before GPUI key bindings. Even
            // unmapped keys and keys after shell exit stay out of the files.
            if cfg!(target_os = "macos")
                && m.platform
                && !m.alt
                && !m.control
                && !m.shift
                && !event.is_held
            {
                match k {
                    "w" => self.close_active_terminal(window, cx),
                    "t" => self.act(EmbeddedTerminal(None), window, cx),
                    _ => {}
                }
            }
            cx.stop_propagation();
            return;
        }
        if event.prefer_character_input {
            return;
        }
        if self.focus.is_focused(window) && !event.is_held && !m.function {
            if let Some(action) = platform_chord(k, m) {
                cx.stop_propagation();
                self.act(action, window, cx);
                return;
            }
            #[cfg(windows)]
            if m.shift && !m.alt && !m.control && !m.platform && k == "f10" {
                let b = self.scroll[s].0.borrow().base_handle.bounds();
                self.open_commands(Some(b.center()), window, cx);
                cx.stop_propagation();
                return;
            }
            if !m.platform
                && !m.control
                && !m.alt
                && k.chars().count() == 1
                && k.chars().all(char::is_alphanumeric)
            {
                self.type_select(k, window, cx);
                cx.stop_propagation();
                return;
            }
        }
        self.prefix = None;
        use Shortcut::{Alt, Plain, Primary};
        let Some(shortcut) = shortcut_mode(k, m, event.is_held) else {
            return;
        };
        if shortcut == Primary && k == "j" {
            self.act(Assistant, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.chat.has_focus(window, cx) {
            if k == "escape" {
                self.focus.focus(window, cx);
                cx.notify();
            }
            return;
        }
        if shortcut == Primary
            && let Some(delta) = zoom_delta(k)
            && self.view(s) == super::View::Grid
        {
            cx.stop_propagation();
            self.act(ResizeGrid(delta), window, cx);
            return;
        }
        let action = match (shortcut, k) {
            (Primary, "t") => NewTab,
            (Primary, "w") => CloseTab(self.browser.panes[s].active),
            (Primary, "l") => Edit(super::Edit::Address),
            (Primary, "f") => Edit(super::Edit::Search),
            (Primary, "k") => Commands,
            (Primary, "a") => SelectAll,
            (Primary, "c") => Copy(false),
            (Primary, "x") => Copy(true),
            (Primary, "v") => Paste,
            (Primary, "z") => Undo,
            (Primary, "r") | (Plain, "f5") => Refresh,
            #[cfg(target_os = "macos")]
            (Primary, "d") => Duplicate,
            #[cfg(target_os = "macos")]
            (Primary, "i") => Info,
            #[cfg(target_os = "macos")]
            (Primary, "1") => View(super::View::Grid),
            #[cfg(target_os = "macos")]
            (Primary, "2") => View(super::View::List),
            #[cfg(target_os = "macos")]
            (Primary, "3") => View(super::View::Columns),
            #[cfg(windows)]
            (Primary, digit) if digit.len() == 1 && matches!(digit.as_bytes()[0], b'1'..=b'9') => {
                Activate(usize::from(digit.as_bytes()[0] - b'1'))
            }
            #[cfg(windows)]
            (Primary, "e") | (Plain, "f3") => Edit(super::Edit::Search),
            #[cfg(windows)]
            (Plain, "f4") => Edit(super::Edit::Address),
            (Primary, ".") => Hidden,
            #[cfg(target_os = "macos")]
            (Primary, "backspace") => Trash,
            #[cfg(windows)]
            (Plain, "delete") => Trash,
            (Primary, "[") => Back,
            (Primary, "]") => Forward,
            (Primary, "up") => Up,
            #[cfg(windows)]
            (Plain, "backspace") => Back,
            #[cfg(target_os = "macos")]
            (Plain, "backspace") => Up,
            (Alt, "left") => Back,
            (Alt, "right") => Forward,
            #[cfg(target_os = "macos")]
            (Primary, "o" | "down") => Open,
            #[cfg(target_os = "macos")]
            (Plain, "enter") => Rename,
            #[cfg(not(target_os = "macos"))]
            (Plain, "enter") => Open,
            (Plain, "f2") => Rename,
            (Plain, "space") => Preview,
            (Plain, "/") => Edit(super::Edit::Filter),
            (Plain, "f6") => Split,
            (Plain, "escape") => {
                if !self.browser.tab(s).selected.is_empty() || self.browser.tab(s).select_after_load
                {
                    self.browser.clear_selection(s);
                    cx.notify();
                    return;
                }
                if !self.browser.tab(s).filter.is_empty() {
                    ClearFilter
                } else if !self.browser.tab(s).search.is_empty() {
                    ClearSearch
                } else {
                    return;
                }
            }
            (Plain, "tab") if self.browser.split => {
                self.focus_pane(1 - s);
                cx.notify();
                return;
            }
            (Plain, "left") if self.view(s) == super::View::Columns && !m.shift => Up,
            (Plain, "right") if self.view(s) == super::View::Columns && !m.shift => {
                let Some(entry) = self.browser.single_entry(s) else {
                    return;
                };
                if entry.navigable() {
                    Go(entry.path.clone())
                } else {
                    Preview
                }
            }
            (Plain, "up" | "down" | "left" | "right") => {
                let cols = self.grid_columns(window);
                let delta = match k {
                    "up" => -(cols as isize),
                    "down" => cols as isize,
                    "left" => -1,
                    _ => 1,
                };
                if let Some(index) = self.browser.step(s, delta, m.shift) {
                    self.restore_offsets[s] = None;
                    self.scroll[s].scroll_to_item(index / cols, ScrollStrategy::Nearest);
                    cx.notify();
                }
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        self.act(action, window, cx);
    }
}

// Only these exact chords override the general modifier guard. In
// particular Ctrl+Alt on Windows can be AltGr input.
fn platform_chord(key: &str, m: gpui::Modifiers) -> Option<Action> {
    use Action::*;
    if primary_modifier(m) && m.shift && !m.alt {
        return match key {
            "n" => Some(Edit(super::Edit::Folder)),
            #[cfg(target_os = "macos")]
            "g" => Some(Edit(super::Edit::Address)),
            #[cfg(windows)]
            "c" => Some(CopyPath),
            #[cfg(windows)]
            "2" => Some(View(super::View::Grid)),
            #[cfg(windows)]
            "3" => Some(View(super::View::Columns)),
            #[cfg(windows)]
            "6" => Some(View(super::View::List)),
            _ => None,
        };
    }
    if m.alt && !m.shift && !m.control {
        #[cfg(target_os = "macos")]
        if m.platform {
            return match key {
                "v" => Some(MovePaste),
                "c" => Some(CopyPath),
                _ => None,
            };
        }
        #[cfg(windows)]
        if !m.platform {
            return match key {
                "enter" => Some(Info),
                "up" => Some(Up),
                "d" => Some(Edit(super::Edit::Address)),
                _ => None,
            };
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shortcut {
    Plain,
    Primary,
    Alt,
}

// Reject unsupported combinations before dispatch. In particular, a redo
// chord must never become a filesystem undo, or AltGr text a paste.
fn shortcut_mode(key: &str, m: gpui::Modifiers, held: bool) -> Option<Shortcut> {
    let arrow = matches!(key, "left" | "right" | "up" | "down");
    if m.function || (held && !arrow) {
        return None;
    }
    if m.platform || m.control {
        if !primary_modifier(m) {
            return None;
        }
        let toggle_hidden = cfg!(target_os = "macos") && key == ".";
        return (!held && !m.alt && (!m.shift || toggle_hidden || matches!(key, "+" | "=")))
            .then_some(Shortcut::Primary);
    }
    if m.alt {
        return (!held && !m.shift && matches!(key, "left" | "right")).then_some(Shortcut::Alt);
    }
    (!m.shift || arrow || key == "tab").then_some(Shortcut::Plain)
}

#[cfg(test)]
mod shortcut_tests {
    use super::{Shortcut, shortcut_mode};
    use gpui::Modifiers;

    #[test]
    fn extra_modifiers_and_auto_repeat_do_not_trigger_file_commands_or_close_windows() {
        let primary = Modifiers {
            platform: cfg!(target_os = "macos"),
            control: cfg!(windows),
            ..Default::default()
        };
        for key in ["z", "v", "w", "x", "j"] {
            assert_eq!(shortcut_mode(key, primary, false), Some(Shortcut::Primary));
            assert_eq!(
                shortcut_mode(
                    key,
                    Modifiers {
                        shift: true,
                        ..primary
                    },
                    false
                ),
                None
            );
            assert_eq!(
                shortcut_mode(
                    key,
                    Modifiers {
                        alt: true,
                        ..primary
                    },
                    false
                ),
                None
            );
            assert_eq!(
                shortcut_mode(
                    key,
                    Modifiers {
                        control: true,
                        platform: true,
                        ..primary
                    },
                    false
                ),
                None
            );
            assert_eq!(shortcut_mode(key, primary, true), None);
        }
        assert_eq!(shortcut_mode("delete", Modifiers::default(), true), None);
    }

    #[test]
    fn shift_selection_and_alt_history_stay_distinct() {
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        assert_eq!(shortcut_mode("down", shift, true), Some(Shortcut::Plain));
        assert_eq!(shortcut_mode("left", alt, false), Some(Shortcut::Alt));
        assert_eq!(shortcut_mode("enter", alt, false), None);
        assert_eq!(shortcut_mode("delete", shift, false), None);
    }
}
