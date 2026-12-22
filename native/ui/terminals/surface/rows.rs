//! Layout and palette handling adapted from gpui-terminal 0.5.0 (MIT, see
//! NOTICE). Size each run by its grid columns, including wide characters,
//! so a fallback font cannot shift the hit targets of the following text.
use super::*;
use alacritty_terminal::{
    term::cell::Flags,
    vte::ansi::{Color, NamedColor, Rgb},
};
use gpui::{FontWeight, rgb};
use gpui_terminal::TerminalPalette;

fn color(value: Color, palette: &TerminalPalette, fallback: u32) -> u32 {
    match value {
        Color::Spec(Rgb { r, g, b }) => u32::from_be_bytes([0, r, g, b]),
        Color::Named(NamedColor::Background) => palette.background,
        Color::Named(NamedColor::Foreground) => palette.foreground,
        Color::Named(c) => palette.ansi.get(c as usize).copied().unwrap_or(fallback),
        Color::Indexed(i @ 0..=15) => palette.ansi[i as usize],
        Color::Indexed(i @ 16..=231) => {
            let channel = |v: u8| [0, 95, 135, 175, 215, 255][(v % 6) as usize];
            let v = i - 16;
            u32::from_be_bytes([0, channel(v / 36), channel(v / 6), channel(v)])
        }
        Color::Indexed(i) => u32::from(8 + (i - 232) * 10) * 0x010101,
    }
}

struct Run {
    fg: u32,
    bg: u32,
    flags: Flags,
    text: String,
    columns: usize,
}

impl Run {
    fn draw(self, width: Pixels) -> Div {
        div()
            .flex_shrink_0()
            .w(width * self.columns as f32)
            .text_color(rgb(self.fg))
            .bg(rgb(self.bg))
            .when(self.flags.contains(Flags::BOLD), |el| {
                el.font_weight(FontWeight::BOLD)
            })
            .when(self.flags.contains(Flags::ITALIC), |el| el.italic())
            .when(self.flags.intersects(Flags::ALL_UNDERLINES), |el| {
                el.underline()
            })
            .when(self.flags.contains(Flags::STRIKEOUT), |el| {
                el.line_through()
            })
            .child(self.text)
    }
}

pub(super) fn render(
    grid: &session::Grid,
    palette: &TerminalPalette,
    cell: Size<Pixels>,
) -> Vec<Div> {
    let term = &grid.term;
    let selection = term.selection.as_ref().and_then(|s| s.to_range(term));
    let cursor = term.grid().cursor.point;
    (0..grid.size().rows)
        .map(|y| {
            let mut runs: Vec<Run> = Vec::new();
            for (x, c) in term.grid()[grid.point(0, y).line].into_iter().enumerate() {
                let flags = c.flags;
                if flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let wide = flags.contains(Flags::WIDE_CHAR);
                let pos = grid.point(x, y);
                let mut fg = color(c.fg, palette, palette.foreground);
                let mut bg = color(c.bg, palette, palette.background);
                if flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if selection
                    .is_some_and(|s| s.contains(pos) || (wide && s.contains(grid.point(x + 1, y))))
                {
                    bg = palette.selection.unwrap_or(fg);
                } else if pos == cursor && term.mode().contains(TermMode::SHOW_CURSOR) {
                    bg = palette.cursor.unwrap_or(fg);
                }
                // CJK fallback glyphs may advance by less than two cells.
                // Give each one its own origin even in a long path.
                if wide
                    || !runs
                        .last()
                        .is_some_and(|run| (run.fg, run.bg, run.flags) == (fg, bg, flags))
                {
                    runs.push(Run {
                        fg,
                        bg,
                        flags,
                        text: String::new(),
                        columns: 0,
                    });
                }
                let run = runs.last_mut().unwrap();
                run.text
                    .push(if c.c == '\t' || flags.contains(Flags::HIDDEN) {
                        ' '
                    } else {
                        c.c
                    });
                if let Some(marks) = c.zerowidth() {
                    run.text.extend(marks);
                }
                run.columns += if wide { 2 } else { 1 };
            }
            row()
                .w_full()
                .flex_shrink_0()
                .h(cell.height)
                .children(runs.into_iter().map(|run| run.draw(cell.width)))
        })
        .collect()
}
