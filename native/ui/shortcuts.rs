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
            return;
        }
        let m = event.keystroke.modifiers;
        let s = self.browser.active_pane;
        if !matches!(self.panel, Panel::None) {
            self.panel_key(k, m, window, cx);
            return;
        }
        if event.prefer_character_input {
            return;
        }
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
            (Primary, "d") => Favorite,
            (Primary, "1") => View(super::View::List),
            (Primary, "2") => View(super::View::Columns),
            (Primary, "3") => View(super::View::Grid),
            (Primary, ".") => Hidden,
            (Primary, "backspace") | (Plain, "delete") => Trash,
            (Primary, "[") => Back,
            (Primary, "]") => Forward,
            (Primary, "up") => Up,
            (Plain, "backspace") => Up,
            (Alt, "left") => Back,
            (Alt, "right") => Forward,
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
