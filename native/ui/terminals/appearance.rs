//! Resolve the preview and live terminal from the same preferences. Programs
//! supplying their own RGB or extended xterm colours keep those colours.
use super::*;
use crate::profile::{Preferences, TerminalTheme};
use gpui_terminal::{TerminalPalette, TerminalStyle};
use std::sync::OnceLock;

pub(in crate::ui) const SIZES: std::ops::RangeInclusive<u8> = 10..=24;

pub(in crate::ui) fn fonts(cx: &App) -> &'static [&'static str] {
    static FONTS: OnceLock<Vec<&str>> = OnceLock::new();
    FONTS.get_or_init(|| {
        let available = cx.text_system().all_font_names();
        let candidates = if cfg!(windows) {
            ["Consolas", "Cascadia Mono", "Courier New", "Lucida Console"]
        } else {
            ["Menlo", "Monaco", "Courier New", "Courier"]
        };
        let mut fonts: Vec<_> = candidates
            .into_iter()
            .filter(|font| available.iter().any(|name| name == font))
            .take(3)
            .collect();
        if fonts.is_empty() {
            fonts.push(candidates[0]);
        }
        fonts
    })
}

pub(in crate::ui) fn style(prefs: &Preferences, cx: &App) -> TerminalStyle {
    let fonts = fonts(cx);
    let family = fonts
        .iter()
        .copied()
        .find(|&name| name == prefs.terminal_font)
        .unwrap_or(fonts[0]);
    let size = prefs.terminal_font_size.clamp(*SIZES.start(), *SIZES.end());
    TerminalStyle::new(family, px(size.into())).palette(
        prefs
            .terminal_theme
            .palette(colors(cx), Theme::global(cx).is_dark()),
    )
}

impl TerminalTheme {
    pub(in crate::ui) const ALL: [Self; 7] = [
        Self::Follow,
        Self::TokyoNight,
        Self::CatppuccinMocha,
        Self::OneDark,
        Self::Dracula,
        Self::GitHubLight,
        Self::SolarizedLight,
    ];

    pub(in crate::ui) fn label(self) -> &'static str {
        match self {
            Self::Follow => "跟随 Filepace",
            Self::TokyoNight => "Tokyo Night",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::OneDark => "One Dark",
            Self::Dracula => "Dracula",
            Self::GitHubLight => "GitHub Light",
            Self::SolarizedLight => "Solarized Light",
        }
    }

    pub(in crate::ui) fn palette(self, p: Palette, dark: bool) -> TerminalPalette {
        // The renderer changes the cursor cell background only. Keep enough
        // contrast with both the glyph under the cursor and the empty grid.
        let (background, foreground, cursor, selection, ansi) = match self {
            Self::Follow => (
                TerminalPalette::rgb(p.surface),
                TerminalPalette::rgb(p.text),
                TerminalPalette::rgb(p.surface.blend(p.accent.opacity(0.52))),
                TerminalPalette::rgb(p.selected),
                if dark {
                    [
                        0x414957, 0xff858e, 0x84d9a3, 0xefc478, 0x82b3ff, 0xd6a4fa, 0x6bd1d7,
                        0xd3d9e4, 0x949fb0, 0xffa5ac, 0xa3efbc, 0xffdc95, 0xaacfff, 0xe4bfff,
                        0x94edea, 0xffffff,
                    ]
                } else {
                    [
                        0x24292f, 0xb42335, 0x176936, 0x845500, 0x1e54b7, 0x79369f, 0x006967,
                        0x525f71, 0x617083, 0xcb263e, 0x167b42, 0x9b6300, 0x2662ce, 0x9943bd,
                        0x007f86, 0x637184,
                    ]
                },
            ),
            Self::TokyoNight => (
                0x1a1b26,
                0xc0caf5,
                0x50679c,
                0x33467c,
                [
                    0x414868, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6,
                    0x7886ad, 0xff9caf, 0xb9f27c, 0xffca80, 0x9bbcff, 0xd0b0ff, 0x9aedfe, 0xe0e6ff,
                ],
            ),
            Self::CatppuccinMocha => (
                0x1e1e2e,
                0xcdd6f4,
                0x736590,
                0x45475a,
                [
                    0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de,
                    0x9399b2, 0xffa1ba, 0xc3f6bd, 0xffedca, 0xa9ccff, 0xffd4f0, 0xb1f5e9, 0xe2e8ff,
                ],
            ),
            Self::OneDark => (
                0x282c34,
                0xabb2bf,
                0x455e7a,
                0x3e4451,
                [
                    0x393f4a, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf,
                    0x858e9f, 0xff8b94, 0xb6e890, 0xffd695, 0x85caff, 0xdd99ed, 0x7cd5dc, 0xe6eaf0,
                ],
            ),
            Self::Dracula => (
                0x282a36,
                0xf8f8f2,
                0x6272a4,
                0x44475a,
                [
                    0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2,
                    0x8291be, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff,
                ],
            ),
            Self::GitHubLight => (
                0xffffff,
                0x24292f,
                0x81b5f7,
                0xb6e3ff,
                [
                    0x24292f, 0xcf222e, 0x116329, 0x805400, 0x0969da, 0x8250df, 0x087990, 0x57606a,
                    0x6e7781, 0xa40e26, 0x1a7f37, 0x936100, 0x0550ae, 0x6639ba, 0x056b7f, 0x424a53,
                ],
            ),
            Self::SolarizedLight => (
                0xfdf6e3,
                0x52666e,
                0x96c8c4,
                0xd8e5dc,
                [
                    0x073642, 0xc43132, 0x637700, 0x906b00, 0x1d71ad, 0xba2b72, 0x167872, 0x586e75,
                    0x637980, 0xbc4818, 0x526d0c, 0x7d5c00, 0x3463a0, 0x655cb6, 0x006d73, 0x405960,
                ],
            ),
        };
        TerminalPalette {
            background,
            foreground,
            ansi,
            cursor: Some(cursor),
            selection: Some(selection),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_follow_tracks_app_appearance() {
        let theme = profile::ColorTheme::Pine;
        for scheme in TerminalTheme::ALL {
            let light = scheme.palette(theme.palette(false), false);
            let dark = scheme.palette(theme.palette(true), true);
            assert_eq!(light != dark, scheme == TerminalTheme::Follow);
            for palette in [light, dark] {
                assert_ne!(palette.background, palette.foreground);
                assert_ne!(palette.selection, Some(palette.background));
                assert_ne!(palette.cursor, Some(palette.foreground));
            }
        }
    }
}
