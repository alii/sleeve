//! Sleeve's own theme: flat, neutral and tight, like studio gear. The only colour is colour that
//! means something: the waveforms, cues, keys and track tags.

use std::sync::OnceLock;

use rune::{Color, El, TextStyle, color::hex, text};
use rune_kit::{Kit, PaletteFocus, PaletteSeed, Radius};

fn c(h: &str) -> Color {
    hex(h).unwrap()
}

pub fn kit(dark: bool) -> &'static Kit {
    static KITS: [OnceLock<Kit>; 2] = [OnceLock::new(), OnceLock::new()];
    // Everything the theme doesn't set (type sizes, motion, glyphs) is Rune's.
    KITS[usize::from(dark)].get_or_init(|| {
        let mut k = rune_theme_opencode::kit(dark).clone();
        let (side, main, ink) = if dark { ("#1b1b1c", "#111112", "#ededee") } else { ("#dededf", "#f3f3f3", "#111112") };
        let from = Kit::from_palette_focus(PaletteSeed { bg: c(main), fg: c(ink), accent: c(ink) }, PaletteFocus::Accent);
        k.c = from.c;
        k.elevation = from.elevation;
        k.ring = from.ring;
        k.blend_over = from.blend_over;
        let i = c(ink);
        k.c.page = c(side);
        k.c.bg_deep = c(side);
        k.c.text_muted = i.alpha(0.68);
        k.c.text_faint = i.alpha(if dark { 0.5 } else { 0.58 });
        k.c.icon_muted = i.alpha(0.68);
        k.c.icon_faint = i.alpha(0.5);
        k.c.border_muted = if dark { c("#2b2b2d") } else { c("#c6c6c8") };
        k.c.border_weak = k.c.border_muted;
        k.c.border_base = if dark { c("#3a3a3d") } else { c("#b2b2b5") };
        k.c.hover = i.alpha(0.05);
        k.c.pressed = i.alpha(0.11);
        k.radius = Radius { xs: 1.0, sm: 2.0, md: 2.0, lg: 2.0, xl: 3.0 };
        k
    })
}

/// The readout face, for times, tempos and other numbers.
pub fn digits(size: f32) -> TextStyle {
    TextStyle { tracking: -0.03 * size, ..TextStyle::new(size, 500.0).mono() }
}

/// A small engraved label.
pub fn label(s: &str, k: &Kit) -> El {
    text(s.to_uppercase()).font(caps()).color(k.c.text_faint)
}
pub fn caps() -> TextStyle {
    TextStyle { tracking: 0.7, ..TextStyle::new(9.5, 600.0) }
}
