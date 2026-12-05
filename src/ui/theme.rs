//! Design tokens for the browser chrome and internal pages.
//!
//! One dark palette, defined once. Chrome painting and the HTML for
//! `kestrel://` pages both pull from here so they can never drift apart.
//! (The `*_hex` helpers exist because internal pages are HTML strings.)

use crate::paint::Color;

pub fn hex(rgb: u32) -> Color {
    hex_a(rgb, 1.0)
}

pub fn hex_a(rgb: u32, alpha: f32) -> Color {
    Color::new(
        ((rgb >> 16) & 0xff) as f32 / 255.0,
        ((rgb >> 8) & 0xff) as f32 / 255.0,
        (rgb & 0xff) as f32 / 255.0,
        alpha,
    )
}

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    /// Tab strip background (darkest surface).
    pub frame: Color,
    /// Toolbar, bookmarks bar and the active tab share this surface.
    pub toolbar: Color,
    /// Inset omnibox field.
    pub omnibox: Color,
    pub omnibox_hover: Color,
    /// Translucent overlays for hover / pressed states.
    pub hover: Color,
    pub hover_strong: Color,
    pub text: Color,
    pub text_dim: Color,
    pub text_faint: Color,
    pub accent: Color,
    pub accent_soft: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub divider: Color,
    /// Floating surfaces: menus, suggestion list.
    pub panel: Color,
    pub panel_border: Color,
    pub shadow: Color,
}

pub fn dark() -> Theme {
    Theme {
        frame: hex(0x0d1015),
        toolbar: hex(0x1c212b),
        omnibox: hex(0x12151b),
        omnibox_hover: hex(0x161a22),
        hover: Color::new(1.0, 1.0, 1.0, 0.07),
        hover_strong: Color::new(1.0, 1.0, 1.0, 0.13),
        text: hex(0xe6eaf2),
        text_dim: hex(0x98a2b3),
        text_faint: hex(0x5c6677),
        accent: hex(0x38bdf8),
        accent_soft: hex_a(0x38bdf8, 0.30),
        success: hex(0x34d399),
        warning: hex(0xfbbf24),
        danger: hex(0xf87171),
        divider: hex(0x2a303c),
        panel: hex(0x1f2430),
        panel_border: hex(0x343b4b),
        shadow: Color::new(0.0, 0.0, 0.0, 0.55),
    }
}

/// Page background shared by internal pages and the surface clear colour.
pub const PAGE_BG_HEX: &str = "#101319";
pub const SURFACE_HEX: &str = "#1a1f29";
pub const SURFACE_BORDER_HEX: &str = "#2a303c";
pub const TEXT_HEX: &str = "#e6eaf2";
pub const TEXT_DIM_HEX: &str = "#98a2b3";
pub const ACCENT_HEX: &str = "#38bdf8";

/// Host part of a URL, without scheme, credentials, port and a leading `www.`.
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    host.strip_prefix("www.").unwrap_or(host).to_string()
}

fn hash(s: &str) -> u32 {
    // FNV-1a: tiny, stable, good enough to spread hues.
    let mut h: u32 = 0x811c9dc5;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}

pub fn hsl(h: f32, s: f32, l: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h % 360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Color::new(r1 + m, g1 + m, b1 + m, 1.0)
}

/// Stable per-site colour used for generated favicons.
pub fn site_color(host: &str) -> Color {
    hsl((hash(host) % 360) as f32, 0.55, 0.52)
}

pub fn color_to_hex(c: Color) -> String {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", q(c.r), q(c.g), q(c.b))
}

/// First letter of a site, uppercased, for generated favicons.
pub fn site_initial(host: &str) -> String {
    host.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_of_strips_scheme_www_port_and_path() {
        assert_eq!(host_of("https://www.example.com/a/b?q=1"), "example.com");
        assert_eq!(host_of("http://user:pw@host.io:8080/x"), "host.io");
        assert_eq!(host_of("kestrel://settings"), "settings");
        assert_eq!(host_of("example.com"), "example.com");
    }

    #[test]
    fn site_color_is_stable_and_distinguishes_sites() {
        assert_eq!(site_color("github.com"), site_color("github.com"));
        assert_ne!(site_color("github.com"), site_color("google.com"));
    }

    #[test]
    fn hex_roundtrip() {
        assert_eq!(color_to_hex(hex(0x38bdf8)), "#38bdf8");
        assert_eq!(site_initial("github.com"), "G");
        assert_eq!(site_initial(""), "?");
    }
}
