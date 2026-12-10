//! What a terminal's colours look like in this application's theme.
//!
//! A program in a terminal asks for colours three ways, and they are not the
//! same kind of request:
//!
//! * **The default foreground and background, and the sixteen ANSI colours.**
//!   These are *roles* — "the error colour", "the quiet colour". A terminal is
//!   expected to supply them, and here they come from the theme's tokens, so
//!   `git status` is red in the theme's red and the dock changes with the
//!   rest of the window when the theme does.
//! * **The other 240 palette entries** (a 6×6×6 cube and 24 greys) and
//!   **24-bit colour**. These are *values*: the program computed the colour it
//!   wants and is entitled to get it. They are passed through untouched.
//!
//! The mapping is the design specification's (§3.9). Two entries, blue and
//! magenta, are the only colours in the whole interface that are not derived
//! from the theme: a program that prints "blue" expects something blue in
//! every theme, and no theme has a blue to give. The specification puts all
//! eight on `Tokens` as `ansi`; until `theme.rs` grows that field this file
//! is where they are computed, and it is the only thing that will change
//! when it does.
//!
//! One deliberate departure: the specification makes every bright colour the
//! normal one mixed a quarter of the way to the text colour. For black that
//! gives a grey too close to the background to read, and "bright black" is
//! what shells use for hints, comments and PowerShell's predictions — text
//! that is meant to be quiet, not invisible. It is `text_muted` here.

use egui::Color32;

use superbackup_core::terminal::{Attrs, Cell, Color};

use crate::gui::theme::{self, Tokens};

/// The two fixed colours, for dark and for light themes (§3.9).
const BLUE: (Color32, Color32) =
    (Color32::from_rgb(0x6F, 0x9F, 0xE8), Color32::from_rgb(0x2F, 0x5F, 0xB8));
const MAGENTA: (Color32, Color32) =
    (Color32::from_rgb(0xC5, 0x8B, 0xE0), Color32::from_rgb(0x8B, 0x3F, 0xB0));

/// The contrast the fixed colours are nudged up to against the background.
const FIXED_CONTRAST: f32 = 4.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub fg: Color32,
    pub bg: Color32,
    pub ansi: [Color32; 16],
    pub cursor: Color32,
    pub selection: Color32,
    pub match_bg: Color32,
    pub match_current_bg: Color32,
    pub match_current_fg: Color32,
}

/// WCAG relative luminance.
pub fn luminance(c: Color32) -> f32 {
    let channel = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(c.r()) + 0.7152 * channel(c.g()) + 0.0722 * channel(c.b())
}

/// WCAG contrast ratio, 1–21.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Move `colour` towards `towards` until it can be read on `bg`.
fn nudged(colour: Color32, bg: Color32, towards: Color32) -> Color32 {
    let mut out = colour;
    for step in 1..=10 {
        if contrast(out, bg) >= FIXED_CONTRAST {
            break;
        }
        out = theme::lerp(colour, towards, step as f32 * 0.08);
    }
    out
}

impl Palette {
    pub fn from_tokens(t: &Tokens) -> Palette {
        let bg = t.bg_code;
        let fg = t.text_primary;
        let pick = |pair: (Color32, Color32)| if t.dark { pair.0 } else { pair.1 };

        let normal = [
            if t.dark { bg } else { fg },
            t.danger.mark,
            t.success.mark,
            t.warning.mark,
            nudged(pick(BLUE), bg, fg),
            nudged(pick(MAGENTA), bg, fg),
            t.info.mark,
            if t.dark { t.text_secondary } else { t.text_muted },
        ];
        let mut ansi = [fg; 16];
        for (index, colour) in normal.into_iter().enumerate() {
            ansi[index] = colour;
            ansi[index + 8] = theme::lerp(colour, fg, 0.25);
        }
        // See the module documentation.
        ansi[8] = t.text_muted;

        Palette {
            fg,
            bg,
            ansi,
            cursor: t.text_primary,
            selection: t.bg_selected,
            match_bg: t.warning.tint_bg,
            match_current_bg: t.accent_fill,
            match_current_fg: t.text_oncolor,
        }
    }

    /// One palette entry.
    pub fn indexed(&self, index: u8) -> Color32 {
        match index {
            0..=15 => self.ansi[index as usize],
            16..=231 => {
                let n = index - 16;
                let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
                Color32::from_rgb(level(n / 36), level((n / 6) % 6), level(n % 6))
            }
            232..=255 => {
                let grey = 8 + 10 * (index - 232);
                Color32::from_rgb(grey, grey, grey)
            }
        }
    }

    fn resolve(&self, color: Color, default: Color32) -> Color32 {
        match color {
            Color::Default => default,
            Color::Indexed(index) => self.indexed(index),
            Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        }
    }

    /// The colours a cell is actually drawn in: `(text, background)`.
    ///
    /// The background is `None` when it is the terminal's own, which is most
    /// cells, so that nothing is painted for them.
    pub fn cell(&self, cell: &Cell) -> (Color32, Option<Color32>) {
        let mut fg = self.resolve(cell.fg, self.fg);
        let mut bg = match cell.bg {
            Color::Default => None,
            other => Some(self.resolve(other, self.bg)),
        };
        if cell.attrs.contains(Attrs::INVERSE) {
            let was_fg = fg;
            fg = bg.unwrap_or(self.bg);
            bg = Some(was_fg);
        }
        if cell.attrs.contains(Attrs::DIM) {
            fg = theme::lerp(fg, bg.unwrap_or(self.bg), 0.45);
        }
        (fg, bg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palettes() -> [Palette; 2] {
        [Palette::from_tokens(&Tokens::dark()), Palette::from_tokens(&Tokens::light())]
    }

    /// The colours a program uses for ordinary coloured text must be legible
    /// on the terminal's own background, in both themes. Black (0) is exempt
    /// in a dark theme by definition — it *is* the background — and so are
    /// white and bright white, which in a light theme are the quiet end.
    #[test]
    fn coloured_text_can_be_read_on_the_terminals_background() {
        for palette in palettes() {
            assert!(contrast(palette.fg, palette.bg) >= 7.0, "plain text is too faint");
            for index in [1, 2, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14] {
                let ratio = contrast(palette.ansi[index], palette.bg);
                assert!(ratio >= 3.0, "colour {index} has contrast {ratio:.2}");
            }
        }
    }

    #[test]
    fn the_six_hues_are_six_different_colours_and_each_has_a_distinct_bright() {
        for palette in palettes() {
            for i in 1..=6 {
                for j in 1..=6 {
                    assert!(i == j || palette.ansi[i] != palette.ansi[j], "{i} and {j} match");
                }
                assert_ne!(palette.ansi[i], palette.ansi[i + 8]);
            }
        }
    }

    #[test]
    fn black_is_darker_than_white_in_both_themes() {
        for palette in palettes() {
            assert!(luminance(palette.ansi[0]) < luminance(palette.ansi[7]));
        }
    }

    #[test]
    fn a_fixed_colour_too_faint_for_its_background_is_moved_until_it_is_not() {
        let bg = Color32::from_rgb(0x30, 0x50, 0x90);
        let fg = Color32::WHITE;
        assert!(contrast(BLUE.0, bg) < FIXED_CONTRAST);
        assert!(contrast(nudged(BLUE.0, bg, fg), bg) >= FIXED_CONTRAST);
        // And one that is already fine is left exactly as it was.
        assert_eq!(nudged(BLUE.0, Color32::BLACK, fg), BLUE.0);
    }

    #[test]
    fn the_colour_cube_and_the_greys_are_the_values_xterm_defines() {
        let palette = Palette::from_tokens(&Tokens::dark());
        assert_eq!(palette.indexed(16), Color32::from_rgb(0, 0, 0));
        assert_eq!(palette.indexed(21), Color32::from_rgb(0, 0, 255));
        assert_eq!(palette.indexed(196), Color32::from_rgb(255, 0, 0));
        assert_eq!(palette.indexed(208), Color32::from_rgb(255, 135, 0));
        assert_eq!(palette.indexed(231), Color32::from_rgb(255, 255, 255));
        assert_eq!(palette.indexed(232), Color32::from_rgb(8, 8, 8));
        assert_eq!(palette.indexed(255), Color32::from_rgb(238, 238, 238));
    }

    #[test]
    fn a_colour_a_program_computed_is_the_colour_it_gets() {
        let palette = Palette::from_tokens(&Tokens::light());
        let cell = Cell { fg: Color::Rgb(1, 2, 3), bg: Color::Rgb(4, 5, 6), ..Cell::BLANK };
        assert_eq!(
            palette.cell(&cell),
            (Color32::from_rgb(1, 2, 3), Some(Color32::from_rgb(4, 5, 6)))
        );
    }

    #[test]
    fn an_ordinary_cell_paints_no_background() {
        let palette = Palette::from_tokens(&Tokens::dark());
        assert_eq!(palette.cell(&Cell::BLANK), (palette.fg, None));
    }

    #[test]
    fn inverse_swaps_the_two_including_the_defaults() {
        let palette = Palette::from_tokens(&Tokens::dark());
        let cell = Cell { attrs: Attrs::INVERSE, ..Cell::BLANK };
        assert_eq!(palette.cell(&cell), (palette.bg, Some(palette.fg)));
        let cell = Cell {
            fg: Color::Indexed(1),
            bg: Color::Indexed(4),
            attrs: Attrs::INVERSE,
            ..Cell::BLANK
        };
        assert_eq!(palette.cell(&cell), (palette.ansi[4], Some(palette.ansi[1])));
    }
}
