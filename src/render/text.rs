//! Font discovery and text measurement shared by the renderer and the UI layer.
//!
//! The browser chrome needs to know how wide a string will be *before* it is
//! drawn (to ellipsise tab titles, size bookmark chips, split a URL into a
//! bright host and a dim path ...). The measurer reads the exact same fonts the
//! GPU glyph brush uses, so what the UI computes is what ends up on screen.

use std::sync::OnceLock;
use wgpu_glyph::ab_glyph::{Font, FontArc, PxScale, ScaleFont};

pub struct UiFonts {
    pub regular: FontArc,
    pub bold: FontArc,
}

static UI_FONTS: OnceLock<UiFonts> = OnceLock::new();

/// Registers the UI fonts used by `measure`. Only the first call wins.
pub fn install(fonts: UiFonts) {
    let _ = UI_FONTS.set(fonts);
}

/// Width in pixels of `text` rendered at `size` px in the UI typeface.
/// Falls back to a coarse estimate before fonts are installed (unit tests).
pub fn measure(text: &str, size: f32, bold: bool) -> f32 {
    let Some(fonts) = UI_FONTS.get() else {
        return text.chars().count() as f32 * size * 0.56;
    };
    let font = if bold { &fonts.bold } else { &fonts.regular };
    let scaled = font.as_scaled(PxScale::from(size));
    let mut width = 0.0;
    let mut prev = None;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(p) = prev {
            width += scaled.kern(p, id);
        }
        width += scaled.h_advance(id);
        prev = Some(id);
    }
    width
}

/// Shortens `text` with an ellipsis so it fits in `max_width` pixels.
pub fn ellipsize(text: &str, size: f32, bold: bool, max_width: f32) -> String {
    if max_width <= 0.0 {
        return String::new();
    }
    if measure(text, size, bold) <= max_width {
        return text.to_string();
    }
    let ell = "…";
    let ell_w = measure(ell, size, bold);
    if ell_w > max_width {
        return String::new();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut candidate = out.clone();
        candidate.push(ch);
        if measure(&candidate, size, bold) + ell_w > max_width {
            break;
        }
        out = candidate;
    }
    let trimmed = out.trim_end().to_string();
    format!("{}{}", trimmed, ell)
}

fn load_first(paths: &[String]) -> Option<FontArc> {
    for p in paths {
        if let Ok(data) = std::fs::read(p) {
            if let Ok(font) = FontArc::try_from_vec(data) {
                return Some(font);
            }
        }
    }
    None
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// Returns `(page_font, ui_regular, ui_bold)`.
///
/// * page font  – what web content is drawn with (Arial-like, as before)
/// * UI regular – the platform UI face (Segoe UI / SF / Inter ...)
/// * UI bold    – semibold/bold variant of the UI face
///
/// Override with `KESTREL_FONT`, `KESTREL_UI_FONT` and `KESTREL_UI_FONT_BOLD`.
pub fn load_fonts() -> (FontArc, FontArc, FontArc) {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
    let win = |f: &str| format!("{}\\Fonts\\{}", windir, f);

    let mut page: Vec<String> = Vec::new();
    let mut ui: Vec<String> = Vec::new();
    let mut ui_bold: Vec<String> = Vec::new();

    if let Ok(p) = std::env::var("KESTREL_FONT") {
        page.push(p);
    }
    if let Ok(p) = std::env::var("KESTREL_UI_FONT") {
        ui.push(p);
    }
    if let Ok(p) = std::env::var("KESTREL_UI_FONT_BOLD") {
        ui_bold.push(p);
    }

    // ── Windows ────────────────────────────────────────────────────────────
    page.extend([win("arial.ttf")]);
    ui.extend([win("segoeui.ttf")]);
    ui_bold.extend([win("seguisb.ttf"), win("segoeuib.ttf")]);

    // ── macOS ──────────────────────────────────────────────────────────────
    page.extend(strs(&[
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/Library/Fonts/Arial.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
    ]));
    ui.extend(strs(&[
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ]));
    ui_bold.extend(strs(&[
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        "/Library/Fonts/Arial Bold.ttf",
    ]));

    // ── Linux ──────────────────────────────────────────────────────────────
    page.extend(strs(&[
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
    ]));
    ui.extend(strs(&[
        "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
        "/usr/share/fonts/truetype/inter/Inter-Regular.ttf",
        "/usr/share/fonts/inter/Inter-Regular.otf",
        "/usr/share/fonts/truetype/roboto/unhinted/RobotoTTF/Roboto-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
    ]));
    ui_bold.extend(strs(&[
        "/usr/share/fonts/opentype/inter/Inter-SemiBold.otf",
        "/usr/share/fonts/truetype/inter/Inter-SemiBold.ttf",
        "/usr/share/fonts/inter/Inter-SemiBold.otf",
        "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-B.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
    ]));

    let ui_regular = load_first(&ui)
        .or_else(|| load_first(&page))
        .unwrap_or_else(|| {
            panic!(
                "Kestrel could not find a usable system font.\n\
                 Set KESTREL_UI_FONT to a .ttf/.otf file. Tried:\n  {}",
                ui.join("\n  ")
            )
        });
    let page_font = load_first(&page).unwrap_or_else(|| ui_regular.clone());
    let ui_bold_font = load_first(&ui_bold).unwrap_or_else(|| ui_regular.clone());
    (page_font, ui_regular, ui_bold_font)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measure_estimate_scales_with_length_and_size() {
        let a = measure("abc", 10.0, false);
        let b = measure("abcdef", 10.0, false);
        let c = measure("abc", 20.0, false);
        assert!(b > a);
        assert!(c > a);
    }

    #[test]
    fn ellipsize_keeps_short_text_and_truncates_long_text() {
        assert_eq!(ellipsize("hi", 12.0, false, 200.0), "hi");
        let long = "a very long page title that cannot possibly fit";
        let cut = ellipsize(long, 12.0, false, 60.0);
        assert!(cut.ends_with('…'));
        assert!(cut.chars().count() < long.chars().count());
        assert!(measure(&cut, 12.0, false) <= 60.0 + 0.01);
        assert_eq!(ellipsize(long, 12.0, false, 0.0), "");
    }

    #[test]
    fn ellipsize_is_char_boundary_safe() {
        // The previous tab-title code sliced bytes and would panic on this.
        let s = "বাংলা ভাষায় একটি অনেক লম্বা শিরোনাম";
        let cut = ellipsize(s, 12.0, false, 50.0);
        assert!(!cut.is_empty());
    }
}
