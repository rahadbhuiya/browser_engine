use super::bookmarks::BookmarkManager;
use super::navbar::NavBarHistory;
use super::theme::{self, ACCENT_HEX, PAGE_BG_HEX, SURFACE_BORDER_HEX, SURFACE_HEX, TEXT_DIM_HEX, TEXT_HEX};

/// Generates title and HTML content for internal `kestrel://` browser scheme URLs.
pub fn render_internal_page(
    url: &str,
    bookmark_mgr: &BookmarkManager,
    history: &NavBarHistory,
) -> Option<(String, String)> {
    let normalized = url.trim().to_ascii_lowercase();

    if normalized == "kestrel://newtab"
        || normalized == "kestrel://"
        || normalized == "kestrel://home"
        || normalized == "about:blank"
    {
        return Some(("New Tab".to_string(), render_newtab_html(bookmark_mgr)));
    }

    if normalized == "kestrel://about" {
        return Some(("About Kestrel".to_string(), render_about_html()));
    }

    if normalized == "kestrel://bookmarks" {
        return Some(("Bookmarks".to_string(), render_bookmarks_html(bookmark_mgr)));
    }

    if normalized == "kestrel://history" {
        return Some(("Browsing History".to_string(), render_history_html(history)));
    }

    if normalized == "kestrel://settings" {
        return Some(("Settings".to_string(), render_settings_html()));
    }

    None
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Shared frame for every settings-style page so they all look like one app.
fn page_shell(title: &str, subtitle: &str, inner: &str) -> String {
    format!(
        r#"
        <div style="background-color: {bg}; min-height: 100vh; padding: 48px 24px 64px 24px; color: {text};">
            <div style="max-width: 760px; margin: 0 auto;">
                <h1 style="color: {text}; font-size: 30px; font-weight: 700; margin: 0 0 6px 0;">{title}</h1>
                <p style="color: {dim}; font-size: 14px; margin: 0 0 28px 0;">{subtitle}</p>
                {inner}
                <p style="margin-top: 28px;">
                    <a href="kestrel://newtab" style="color: {accent}; text-decoration: none; font-size: 14px;">&larr; Back to New Tab</a>
                </p>
            </div>
        </div>
        "#,
        bg = PAGE_BG_HEX,
        text = TEXT_HEX,
        dim = TEXT_DIM_HEX,
        accent = ACCENT_HEX,
        title = title,
        subtitle = subtitle,
        inner = inner,
    )
}

fn card(heading: &str, inner: &str) -> String {
    format!(
        r#"<div style="background-color: {surface}; border-radius: 14px; padding: 22px 24px; border: 1px solid {border}; margin-bottom: 16px;">
            <h3 style="color: {text}; font-size: 15px; font-weight: 700; margin: 0 0 12px 0;">{heading}</h3>
            {inner}
        </div>"#,
        surface = SURFACE_HEX,
        border = SURFACE_BORDER_HEX,
        text = TEXT_HEX,
        heading = heading,
        inner = inner,
    )
}

/// One "label  value" row inside a card (two grid columns, so values line up).
fn row(label: &str, value: &str, value_color: &str) -> String {
    format!(
        r#"<div style="display: grid; grid-template-columns: 230px 1fr; padding: 9px 0; border-bottom: 1px solid {border};">
            <div style="color: {dim}; font-size: 14px;">{label}</div>
            <div style="color: {vc}; font-size: 14px;">{value}</div>
        </div>"#,
        border = SURFACE_BORDER_HEX,
        dim = TEXT_DIM_HEX,
        label = label,
        vc = value_color,
        value = value,
    )
}

fn render_newtab_html(bookmark_mgr: &BookmarkManager) -> String {
    let mut tiles = String::new();
    for bm in bookmark_mgr.items.iter().take(8) {
        let host = theme::host_of(&bm.url);
        let color = theme::color_to_hex(theme::site_color(&host));
        tiles.push_str(&format!(
            r#"<div style="height: 70px; padding: 18px 8px 8px 8px; background-color: {surface}; border: 1px solid {border}; border-radius: 16px; text-align: center;">
                <div style="width: 44px; height: 34px; margin: 0 auto 10px auto; background-color: {color}; border-radius: 14px; color: #ffffff; font-size: 20px; font-weight: 700; text-align: center; padding-top: 10px;">{initial}</div>
                <div style="text-align: center;"><a href="{url}" style="color: {text}; font-size: 13px; text-decoration: none;">{title}</a></div>
            </div>"#,
            url = esc(&bm.url),
            surface = SURFACE_HEX,
            border = SURFACE_BORDER_HEX,
            color = color,
            initial = esc(&theme::site_initial(&host)),
            text = TEXT_HEX,
            title = esc(&bm.title),
        ));
    }

    format!(
        r#"
        <div style="background-color: {bg}; min-height: 100vh; padding: 84px 24px 80px 24px; color: {text}; text-align: center;">
            <div style="max-width: 640px; margin: 0 auto; text-align: center;">
                <h1 style="color: {text}; font-size: 54px; font-weight: 700; margin: 0 0 6px 0; text-align: center;">KESTREL</h1>
                <p style="color: {dim}; font-size: 14px; margin: 0 0 34px 0; text-align: center;">A fast, private browser engine written in Rust</p>

                <div style="background-color: {surface}; border: 1px solid {border}; border-radius: 28px; padding: 15px 26px; max-width: 580px; margin: 0 auto; text-align: left;">
                    <a href="kestrel://search" style="color: {dim}; font-size: 15px; text-decoration: none;">Search the web or type a URL</a>
                </div>

                <div style="display: grid; grid-template-columns: 130px 130px 130px 130px; gap: 14px; margin: 40px auto 0 auto; max-width: 562px;">
                    {tiles}
                </div>
            </div>
        </div>
        "#,
        bg = PAGE_BG_HEX,
        text = TEXT_HEX,
        dim = TEXT_DIM_HEX,
        surface = SURFACE_HEX,
        border = SURFACE_BORDER_HEX,
        tiles = tiles,
    )
}

fn render_about_html() -> String {
    let mission = card(
        "Philosophy &amp; Mission",
        &format!(
            r#"<p style="color: {dim}; font-size: 14px; line-height: 1.6; margin: 0;">
                Modern web browsers have become multi-gigabyte monolithic operating systems dominated by single-vendor monopolies.
                <strong>Kestrel</strong> is an exploration into first-principles systems engineering: proving that a fast, secure,
                and memory-safe Zero-Chromium web browser engine can be built without a single line of Chromium or WebKit C++ code.
            </p>"#,
            dim = TEXT_DIM_HEX
        ),
    );
    let roadmap_rows = [
        ("v0.1.0", "HTML5 tokenizer, tree builder &amp; arena DOM"),
        ("v0.2.0", "CSSOM parser, flexbox layout &amp; GPU paint list"),
        ("v0.3.0", "TLS 1.3 networking, bytecode JS VM &amp; sandbox"),
        ("v0.4.0", "DOM events, interactive forms &amp; media streaming"),
        ("v0.5.0", "User-agent stylesheet, CSS variables &amp; attribute selectors"),
        ("v0.6.0", "CSS Grid, multi-line flexbox &amp; media queries"),
    ]
    .iter()
    .map(|(v, d)| row(v, d, TEXT_HEX))
    .collect::<String>();

    page_shell(
        "About Kestrel Browser",
        "Version 0.6.0 &bull; Built from scratch in pure Rust by Rahad Bhuiya",
        &format!("{}{}", mission, card("Milestone Roadmap", &roadmap_rows)),
    )
}

fn render_bookmarks_html(bookmark_mgr: &BookmarkManager) -> String {
    let mut items_html = String::new();
    if bookmark_mgr.items.is_empty() {
        items_html.push_str(&format!(
            r#"<p style="color: {}; font-size: 14px; margin: 0;">No bookmarks saved yet. Press Ctrl+D on any page to bookmark it!</p>"#,
            TEXT_DIM_HEX
        ));
    } else {
        for bm in &bookmark_mgr.items {
            items_html.push_str(&format!(
                r#"<div style="padding: 11px 0; border-bottom: 1px solid {border};">
                    <a href="{url}" style="color: {text}; font-weight: 600; text-decoration: none; font-size: 15px;">{title}</a>
                    <p style="color: {dim}; font-size: 12px; margin: 3px 0 0 0;">{url_text}</p>
                </div>"#,
                border = SURFACE_BORDER_HEX,
                text = TEXT_HEX,
                dim = TEXT_DIM_HEX,
                url = esc(&bm.url),
                title = esc(&bm.title),
                url_text = esc(&bm.url),
            ));
        }
    }
    page_shell(
        "Saved Bookmarks",
        "Manage your saved web destinations.",
        &card("All bookmarks", &items_html),
    )
}

fn render_history_html(history: &NavBarHistory) -> String {
    let mut all_history: Vec<&String> = history.back_stack.iter().collect();
    if let Some(ref curr) = history.current_url {
        all_history.push(curr);
    }

    let mut items_html = String::new();
    if all_history.is_empty() {
        items_html.push_str(&format!(
            r#"<p style="color: {}; font-size: 14px; margin: 0;">No browsing history recorded yet.</p>"#,
            TEXT_DIM_HEX
        ));
    } else {
        for url in all_history.iter().rev() {
            items_html.push_str(&format!(
                r#"<div style="padding: 10px 0; border-bottom: 1px solid {border};">
                    <a href="{url}" style="color: {text}; text-decoration: none; font-size: 14px;">{label}</a>
                </div>"#,
                border = SURFACE_BORDER_HEX,
                text = TEXT_HEX,
                url = esc(url),
                label = esc(url),
            ));
        }
    }
    page_shell(
        "Browsing History",
        "Previously visited web pages.",
        &card("Recent", &items_html),
    )
}

fn render_settings_html() -> String {
    let ok = "#34d399";
    let privacy = [
        ("Tracker protection", "Enabled (Strict)"),
        ("Content Security Policy", "Enforced"),
        ("TLS protocol", "TLS 1.3 / ring"),
        ("Cookie isolation", "First-party domain isolated"),
    ]
    .iter()
    .map(|(l, v)| row(l, v, ok))
    .collect::<String>();
    let graphics = [
        ("Backend", "wgpu (Vulkan / DX12 / Metal)"),
        ("Glyph rasterizer", "wgpu_glyph GPU atlas cache"),
    ]
    .iter()
    .map(|(l, v)| row(l, v, TEXT_HEX))
    .collect::<String>();

    page_shell(
        "Kestrel Settings",
        "Engine and privacy configuration.",
        &format!(
            "{}{}",
            card("Privacy &amp; Security", &privacy),
            card("Graphics &amp; Compositor", &graphics)
        ),
    )
}
