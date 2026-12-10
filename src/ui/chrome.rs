//! Native browser chrome: tab strip, toolbar, omnibox, bookmarks bar and the
//! popups that hang off them (⋮ menu, omnibox suggestions, context menu).
//!
//! The module is split in three clean steps so painting and clicking can never
//! disagree about where things are:
//!
//! 1. [`ChromeLayout::compute`]   – pure geometry from (window size, scale, state)
//! 2. [`build_chrome_display_list`] – turns a layout into GPU paint commands
//! 3. [`hit_test_chrome`]         – maps a pixel back to a [`ChromeClick`]
//!
//! All numbers in this file are *logical* pixels multiplied by the window scale
//! factor, so the chrome stays the right physical size on HiDPI displays.

use super::address_bar::{Suggestion, SuggestionKind};
use super::bookmarks::BookmarkManager;
use super::context_menu::ContextMenu;
use super::tab::TabManager;
use super::theme::{self, Theme};
use crate::layout::box_model::Rect;
use crate::paint::{Color, Icon, PaintCommand};
use crate::render::text as txt;

pub const TAB_BAR_HEIGHT: f32 = 40.0;
pub const TOOLBAR_HEIGHT: f32 = 44.0;
pub const BOOKMARKS_BAR_HEIGHT: f32 = 32.0;

// ─────────────────────────────────────────────────────────────────────────────
// Public types
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    NewTab,
    Bookmarks,
    History,
    Privacy,
    DevTools,
    ToggleBookmarksBar,
    Settings,
    About,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChromeClick {
    Tab(usize),
    CloseTab(usize),
    NewTab,
    Back,
    Forward,
    Reload,
    Omnibox,
    SecurityChip,
    BookmarkToggle,
    ShieldToggle,
    DevToolsToggle,
    BookmarkUrl(String),
    MenuButton,
    MenuItem(MenuAction),
    Suggestion(usize),
    /// A non-interactive part of an open popup (swallows the click).
    Overlay,
    None,
}

/// Interaction state the chrome needs to draw itself.
#[derive(Debug, Clone)]
pub struct ChromeState {
    pub hover: ChromeClick,
    pub omnibox_focused: bool,
    /// Caret (char index) and non-empty selection range of the omnibox.
    pub cursor: usize,
    pub selection: Option<(usize, usize)>,
    pub menu_open: bool,
    pub show_bookmarks_bar: bool,
    pub suggestions: Vec<Suggestion>,
    pub suggestion_index: usize,
    /// Seconds since start; drives the spinner and the progress bar.
    pub time: f32,
}

impl Default for ChromeState {
    fn default() -> Self {
        ChromeState {
            hover: ChromeClick::None,
            omnibox_focused: false,
            cursor: 0,
            selection: None,
            menu_open: false,
            show_bookmarks_bar: true,
            suggestions: Vec::new(),
            suggestion_index: 0,
            time: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    Internal,
    Secure,
    Insecure,
    Other,
}

pub fn security_of(url: &str) -> Security {
    let u = url.trim().to_ascii_lowercase();
    if u.starts_with("kestrel://") || u.starts_with("about:") || u.is_empty() {
        Security::Internal
    } else if u.starts_with("https://") {
        Security::Secure
    } else if u.starts_with("http://") {
        Security::Insecure
    } else {
        Security::Other
    }
}

struct MenuEntry {
    action: MenuAction,
    label: &'static str,
    shortcut: &'static str,
    icon: Icon,
    separator_before: bool,
}

const MENU: [MenuEntry; 8] = [
    MenuEntry { action: MenuAction::NewTab, label: "New tab", shortcut: "Ctrl+T", icon: Icon::Plus, separator_before: false },
    MenuEntry { action: MenuAction::Bookmarks, label: "Bookmarks", shortcut: "", icon: Icon::Star, separator_before: false },
    MenuEntry { action: MenuAction::History, label: "History", shortcut: "", icon: Icon::Clock, separator_before: false },
    MenuEntry { action: MenuAction::Privacy, label: "Privacy shield", shortcut: "Ctrl+P", icon: Icon::ShieldCheck, separator_before: true },
    MenuEntry { action: MenuAction::DevTools, label: "Developer tools", shortcut: "F12", icon: Icon::Code, separator_before: false },
    MenuEntry { action: MenuAction::ToggleBookmarksBar, label: "Bookmarks bar", shortcut: "Ctrl+Shift+B", icon: Icon::Check, separator_before: false },
    MenuEntry { action: MenuAction::Settings, label: "Settings", shortcut: "", icon: Icon::Gear, separator_before: true },
    MenuEntry { action: MenuAction::About, label: "About Kestrel", shortcut: "", icon: Icon::Info, separator_before: false },
];

// ─────────────────────────────────────────────────────────────────────────────
// Geometry
// ─────────────────────────────────────────────────────────────────────────────

fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, width: w, height: h }
}

fn contains(rect: &Rect, x: f32, y: f32) -> bool {
    x >= rect.x && x < rect.x + rect.width && y >= rect.y && y < rect.y + rect.height
}

fn center_square(rect: &Rect, size: f32) -> Rect {
    r(
        rect.x + (rect.width - size) / 2.0,
        rect.y + (rect.height - size) / 2.0,
        size,
        size,
    )
}

#[derive(Debug, Clone)]
pub struct TabSlot {
    pub index: usize,
    pub rect: Rect,
    pub close: Rect,
    pub show_close: bool,
}

#[derive(Debug, Clone)]
pub struct ChromeLayout {
    pub scale: f32,
    pub width: f32,
    pub tab_bar_h: f32,
    pub toolbar_y: f32,
    pub toolbar_h: f32,
    pub bookmarks_y: f32,
    pub bookmarks_h: f32,
    /// Height of the whole chrome; page content starts here.
    pub total_h: f32,

    pub tabs: Vec<TabSlot>,
    pub new_tab: Rect,
    pub back: Rect,
    pub forward: Rect,
    pub reload: Rect,
    pub omnibox: Rect,
    pub chip: Rect,
    pub star: Rect,
    pub shield: Rect,
    pub menu_btn: Rect,
    pub bookmark_chips: Vec<(Rect, usize)>,

    pub menu_panel: Option<Rect>,
    pub menu_items: Vec<(Rect, MenuAction)>,
    pub sugg_panel: Option<Rect>,
    pub sugg_rows: Vec<Rect>,
}

impl ChromeLayout {
    pub fn compute(
        width_px: f32,
        scale: f32,
        tabs: &TabManager,
        bookmarks: &BookmarkManager,
        state: &ChromeState,
        blocked_trackers: usize,
    ) -> Self {
        let s = scale.max(0.5);
        let u = |v: f32| v * s;
        let width = width_px.max(u(600.0));

        let tab_bar_h = u(TAB_BAR_HEIGHT);
        let toolbar_y = tab_bar_h;
        let toolbar_h = u(TOOLBAR_HEIGHT);
        let bookmarks_y = toolbar_y + toolbar_h;
        let bookmarks_h = if state.show_bookmarks_bar { u(BOOKMARKS_BAR_HEIGHT) } else { 0.0 };
        let total_h = bookmarks_y + bookmarks_h;

        // ── Tab strip ───────────────────────────────────────────────────────
        let n = tabs.tabs.len().max(1);
        let left = u(8.0);
        let new_btn = u(28.0);
        let avail = width - left - u(8.0) - new_btn - u(8.0);
        let tab_w = (avail / n as f32).clamp(u(76.0), u(240.0));
        let tab_y = u(6.0);
        let tab_h = tab_bar_h - tab_y;
        let mut tab_slots = Vec::with_capacity(tabs.tabs.len());
        for i in 0..tabs.tabs.len() {
            let x = left + i as f32 * tab_w;
            let rect = r(x, tab_y, tab_w, tab_h);
            let close = r(x + tab_w - u(28.0), tab_y + (tab_h - u(20.0)) / 2.0, u(20.0), u(20.0));
            let show_close = i == tabs.active_index || tab_w >= u(112.0);
            tab_slots.push(TabSlot { index: i, rect, close, show_close });
        }
        let new_tab = r(
            (left + tabs.tabs.len() as f32 * tab_w + u(4.0)).min(width - u(8.0) - new_btn),
            tab_y + (tab_h - new_btn) / 2.0,
            new_btn,
            new_btn,
        );

        // ── Toolbar ─────────────────────────────────────────────────────────
        let btn = u(32.0);
        let by = toolbar_y + (toolbar_h - btn) / 2.0;
        let back = r(u(10.0), by, btn, btn);
        let forward = r(u(10.0) + u(34.0), by, btn, btn);
        let reload = r(u(10.0) + u(68.0), by, btn, btn);
        let menu_btn = r(width - u(10.0) - btn, by, btn, btn);

        let omni_h = u(34.0);
        let omni_y = toolbar_y + (toolbar_h - omni_h) / 2.0;
        let omni_x = reload.x + btn + u(10.0);
        let omni_w = (menu_btn.x - u(10.0) - omni_x).max(u(200.0));
        let omnibox = r(omni_x, omni_y, omni_w, omni_h);

        let sec = security_of(tabs.active_tab().display_url());
        let chip_h = u(26.0);
        let chip_w = if sec == Security::Insecure {
            u(26.0) + txt::measure("Not secure", u(12.0), false) + u(4.0)
        } else {
            u(26.0)
        };
        let chip = r(omni_x + u(4.0), omni_y + (omni_h - chip_h) / 2.0, chip_w, chip_h);

        let small = u(28.0);
        let ctl_y = omni_y + (omni_h - small) / 2.0;
        let star = r(omni_x + omni_w - u(6.0) - small, ctl_y, small, small);
        let shield_w = if blocked_trackers > 0 {
            u(28.0) + txt::measure(&blocked_trackers.to_string(), u(11.5), true) + u(2.0)
        } else {
            small
        };
        let shield = r(star.x - u(2.0) - shield_w, ctl_y, shield_w, small);

        // ── Bookmarks bar ───────────────────────────────────────────────────
        let mut chips = Vec::new();
        if state.show_bookmarks_bar {
            let chip_h = u(26.0);
            let cy = bookmarks_y + (bookmarks_h - chip_h) / 2.0;
            let mut x = u(10.0);
            for (i, bm) in bookmarks.items.iter().enumerate() {
                let label_w = txt::measure(&bm.title, u(12.5), false).min(u(150.0));
                let w = u(8.0) + u(14.0) + u(6.0) + label_w + u(10.0);
                if x + w > width - u(10.0) {
                    break;
                }
                chips.push((r(x, cy, w, chip_h), i));
                x += w + u(2.0);
            }
        }

        // ── Popups ──────────────────────────────────────────────────────────
        let mut menu_panel = None;
        let mut menu_items = Vec::new();
        if state.menu_open {
            let w = u(276.0);
            let pad = u(6.0);
            let item_h = u(34.0);
            let sep_h = u(9.0);
            let mut h = pad * 2.0;
            for e in MENU.iter() {
                if e.separator_before {
                    h += sep_h;
                }
                h += item_h;
            }
            let x = (width - u(10.0) - w).max(u(4.0));
            let y = menu_btn.y + btn + u(6.0);
            let mut cy = y + pad;
            for e in MENU.iter() {
                if e.separator_before {
                    cy += sep_h;
                }
                menu_items.push((r(x + pad, cy, w - pad * 2.0, item_h), e.action));
                cy += item_h;
            }
            menu_panel = Some(r(x, y, w, h));
        }

        let mut sugg_panel = None;
        let mut sugg_rows = Vec::new();
        if state.omnibox_focused && !state.suggestions.is_empty() {
            let pad = u(6.0);
            let row_h = u(40.0);
            let h = pad * 2.0 + row_h * state.suggestions.len() as f32;
            let panel = r(omni_x, omni_y + omni_h + u(6.0), omni_w, h);
            for i in 0..state.suggestions.len() {
                sugg_rows.push(r(
                    panel.x + pad,
                    panel.y + pad + i as f32 * row_h,
                    panel.width - pad * 2.0,
                    row_h,
                ));
            }
            sugg_panel = Some(panel);
        }

        ChromeLayout {
            scale: s,
            width,
            tab_bar_h,
            toolbar_y,
            toolbar_h,
            bookmarks_y,
            bookmarks_h,
            total_h,
            tabs: tab_slots,
            new_tab,
            back,
            forward,
            reload,
            omnibox,
            chip,
            star,
            shield,
            menu_btn,
            bookmark_chips: chips,
            menu_panel,
            menu_items,
            sugg_panel,
            sugg_rows,
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Hit testing
// ─────────────────────────────────────────────────────────────────────────────

/// Maps a pixel to the chrome element under it.
pub fn hit_test_chrome(
    x: f32,
    y: f32,
    layout: &ChromeLayout,
    bookmarks: &BookmarkManager,
) -> ChromeClick {
    // Popups sit on top of everything, so they win first.
    if let Some(panel) = &layout.menu_panel {
        for (rect, action) in &layout.menu_items {
            if contains(rect, x, y) {
                return ChromeClick::MenuItem(*action);
            }
        }
        if contains(panel, x, y) {
            return ChromeClick::Overlay;
        }
    }
    if let Some(panel) = &layout.sugg_panel {
        for (i, rect) in layout.sugg_rows.iter().enumerate() {
            if contains(rect, x, y) {
                return ChromeClick::Suggestion(i);
            }
        }
        if contains(panel, x, y) {
            return ChromeClick::Overlay;
        }
    }

    if y >= layout.total_h || y < 0.0 {
        return ChromeClick::None;
    }

    if y < layout.tab_bar_h {
        for slot in &layout.tabs {
            if slot.show_close && contains(&slot.close, x, y) {
                return ChromeClick::CloseTab(slot.index);
            }
            if contains(&slot.rect, x, y) {
                return ChromeClick::Tab(slot.index);
            }
        }
        if contains(&layout.new_tab, x, y) {
            return ChromeClick::NewTab;
        }
        return ChromeClick::None;
    }

    if y < layout.bookmarks_y {
        if contains(&layout.menu_btn, x, y) {
            return ChromeClick::MenuButton;
        }
        if contains(&layout.back, x, y) {
            return ChromeClick::Back;
        }
        if contains(&layout.forward, x, y) {
            return ChromeClick::Forward;
        }
        if contains(&layout.reload, x, y) {
            return ChromeClick::Reload;
        }
        if contains(&layout.star, x, y) {
            return ChromeClick::BookmarkToggle;
        }
        if contains(&layout.shield, x, y) {
            return ChromeClick::ShieldToggle;
        }
        if contains(&layout.chip, x, y) {
            return ChromeClick::SecurityChip;
        }
        if contains(&layout.omnibox, x, y) {
            return ChromeClick::Omnibox;
        }
        return ChromeClick::None;
    }

    for (rect, idx) in &layout.bookmark_chips {
        if contains(rect, x, y) {
            if let Some(bm) = bookmarks.items.get(*idx) {
                return ChromeClick::BookmarkUrl(bm.url.clone());
            }
        }
    }
    ChromeClick::None
}

/// Cursor shape the pointer should show over a chrome element.
pub fn is_clickable(click: &ChromeClick) -> bool {
    !matches!(click, ChromeClick::None | ChromeClick::Overlay | ChromeClick::Omnibox)
}

// ─────────────────────────────────────────────────────────────────────────────
// Painting
// ─────────────────────────────────────────────────────────────────────────────

struct Painter {
    cmds: Vec<PaintCommand>,
    t: Theme,
    s: f32,
}

impl Painter {
    fn rect(&mut self, rect: Rect, color: Color, radius: f32) {
        self.cmds.push(PaintCommand::DrawRect { rect, color, border_radius: radius, is_fixed: true });
    }

    fn border(&mut self, rect: Rect, color: Color, radius: f32, width: f32) {
        self.cmds.push(PaintCommand::DrawBorder { rect, color, border_radius: radius, width, is_fixed: true });
    }

    fn shadow(&mut self, rect: Rect, radius: f32, blur: f32, offset_y: f32) {
        let rect = r(rect.x, rect.y + offset_y, rect.width, rect.height);
        self.cmds.push(PaintCommand::DrawShadow {
            rect,
            color: self.t.shadow,
            border_radius: radius,
            blur,
            is_fixed: true,
        });
    }

    fn icon(&mut self, icon: Icon, rect: Rect, color: Color, stroke: f32) {
        self.cmds.push(PaintCommand::DrawIcon { icon, rect, color, stroke, rotation: 0.0, is_fixed: true });
    }

    /// Left-aligned label vertically centred on `cy`.
    fn label(&mut self, text: &str, x: f32, cy: f32, color: Color, size: f32, bold: bool) {
        if text.is_empty() {
            return;
        }
        let h = size * 1.6;
        self.cmds.push(PaintCommand::DrawLabel {
            text: text.to_string(),
            rect: r(x, cy - h / 2.0, txt::measure(text, size, bold), h),
            color,
            font_size: size,
            bold,
            is_fixed: true,
        });
    }

    fn label_centered(&mut self, text: &str, cx: f32, cy: f32, color: Color, size: f32, bold: bool) {
        let w = txt::measure(text, size, bold);
        self.label(text, cx - w / 2.0, cy, color, size, bold);
    }

    fn icon_button(&mut self, rect: Rect, icon: Icon, color: Color, hovered: bool, icon_px: f32, stroke: f32) {
        if hovered {
            let c = self.t.hover;
            self.rect(rect, c, rect.height / 2.0);
        }
        let ic = center_square(&rect, icon_px * self.s);
        self.icon(icon, ic, color, stroke * self.s);
    }

    /// Generated favicon: coloured tile with the site's initial.
    fn favicon(&mut self, rect: Rect, url: &str) {
        let sec = security_of(url);
        let (color, letter) = if sec == Security::Internal {
            (self.t.accent, "K".to_string())
        } else {
            let host = theme::host_of(url);
            (theme::site_color(&host), theme::site_initial(&host))
        };
        self.rect(rect, color, rect.width * 0.28);
        let dark = if sec == Security::Internal { theme::hex(0x06222f) } else { Color::new(1.0, 1.0, 1.0, 0.95) };
        self.label_centered(&letter, rect.x + rect.width / 2.0, rect.y + rect.height / 2.0 + 0.5 * self.s, dark, rect.width * 0.64, true);
    }
}

/// Splits a URL into the pieces the omnibox shows when it is not being edited:
/// the host/page name is bright, scheme and path are dimmed.
fn display_segments(url: &str, t: &Theme) -> Vec<(String, Color)> {
    let trimmed = url.trim();
    if let Some(rest) = trimmed.strip_prefix("kestrel://") {
        return vec![("kestrel://".to_string(), t.text_dim), (rest.to_string(), t.text)];
    }
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    match rest.find(['/', '?', '#']) {
        Some(i) => {
            let (host, path) = rest.split_at(i);
            let mut v = vec![(host.to_string(), t.text)];
            if path != "/" {
                v.push((path.to_string(), t.text_dim));
            }
            v
        }
        None => vec![(rest.to_string(), t.text)],
    }
}

/// Builds the paint commands for the whole browser chrome. Everything after the
/// first `BeginOverlay` is drawn above page content; popups get a second overlay
/// so they cover the chrome's own text as well.
pub fn build_chrome_display_list(
    layout: &ChromeLayout,
    tabs: &TabManager,
    state: &ChromeState,
    address_text: &str,
    is_bookmarked: bool,
    blocked_trackers: usize,
    bookmarks: &BookmarkManager,
) -> Vec<PaintCommand> {
    let s = layout.scale;
    let u = |v: f32| v * s;
    let t = theme::dark();
    let mut p = Painter { cmds: Vec::new(), t, s };
    let hair = s.max(1.0).round();
    let width = layout.width;
    let active_url = tabs.active_tab().display_url().to_string();
    let loading = tabs.active_tab().loading.is_some();

    p.cmds.push(PaintCommand::BeginOverlay);

    // ── 1. Tab strip ────────────────────────────────────────────────────────
    p.rect(r(0.0, 0.0, width, layout.tab_bar_h), t.frame, 0.0);

    let hovered_tab = match &state.hover {
        ChromeClick::Tab(i) | ChromeClick::CloseTab(i) => Some(*i),
        _ => None,
    };

    for slot in &layout.tabs {
        let i = slot.index;
        let is_active = i == tabs.active_index;
        let tab = &tabs.tabs[i];
        let rect = slot.rect;
        let cy = rect.y + rect.height / 2.0;

        if is_active {
            // Body reaches into the toolbar so both read as one surface.
            p.rect(r(rect.x, rect.y, rect.width, rect.height + u(6.0)), t.toolbar, u(10.0));
            // Concave "flares" where the tab meets the toolbar.
            let fr = u(8.0);
            let bottom = layout.tab_bar_h;
            p.rect(r(rect.x - fr, bottom - fr, fr, fr), t.toolbar, 0.0);
            p.rect(r(rect.x - fr * 2.0, bottom - fr * 2.0, fr * 2.0, fr * 2.0), t.frame, fr);
            p.rect(r(rect.x + rect.width, bottom - fr, fr, fr), t.toolbar, 0.0);
            p.rect(r(rect.x + rect.width, bottom - fr * 2.0, fr * 2.0, fr * 2.0), t.frame, fr);
        } else {
            if hovered_tab == Some(i) {
                p.rect(r(rect.x + u(2.0), rect.y + u(2.0), rect.width - u(4.0), rect.height - u(4.0)), t.hover, u(8.0));
            }
            // Hairline separator between two quiet neighbours.
            let next_active = i + 1 == tabs.active_index;
            let next_hover = hovered_tab == Some(i + 1);
            let this_hover = hovered_tab == Some(i);
            if i + 1 < tabs.tabs.len() && !next_active && !next_hover && !this_hover {
                p.rect(r(rect.x + rect.width - hair, cy - u(8.0), hair, u(16.0)), t.divider, 0.0);
            }
        }

        // Favicon + title
        let fav = u(16.0);
        let fav_rect = r(rect.x + u(12.0), cy - fav / 2.0, fav, fav);
        if tab.loading.is_some() {
            p.cmds.push(PaintCommand::DrawIcon {
                icon: Icon::Spinner,
                rect: fav_rect,
                color: t.accent,
                stroke: u(2.0),
                rotation: state.time * 6.5,
                is_fixed: true,
            });
        } else {
            p.favicon(fav_rect, &tab.url);
        }
        let title_x = rect.x + u(36.0);
        let title_right = if slot.show_close { slot.close.x - u(4.0) } else { rect.x + rect.width - u(10.0) };
        let loading_title;
        let title = if let Some(l) = &tab.loading {
            loading_title = theme::host_of(&l.url);
            if loading_title.is_empty() { "Loading…" } else { loading_title.as_str() }
        } else if tab.title.trim().is_empty() {
            "Untitled"
        } else {
            tab.title.trim()
        };
        let size = u(12.5);
        let shown = txt::ellipsize(title, size, false, title_right - title_x);
        let color = if is_active { t.text } else { t.text_dim };
        p.label(&shown, title_x, cy, color, size, false);

        // Close button
        if slot.show_close {
            let hot = state.hover == ChromeClick::CloseTab(i);
            if hot {
                p.rect(slot.close, t.hover_strong, slot.close.height / 2.0);
            }
            let ic = center_square(&slot.close, u(10.0));
            p.icon(Icon::Close, ic, if hot || is_active { t.text } else { t.text_dim }, u(1.4));
        }
    }

    // New tab button
    p.icon_button(
        layout.new_tab,
        Icon::Plus,
        t.text_dim,
        state.hover == ChromeClick::NewTab,
        16.0,
        1.6,
    );

    // ── 2. Toolbar ──────────────────────────────────────────────────────────
    p.rect(r(0.0, layout.toolbar_y, width, layout.toolbar_h + layout.bookmarks_h), t.toolbar, 0.0);

    let hist = &tabs.active_tab().history;
    let (can_back, can_fwd) = (hist.can_go_back(), hist.can_go_forward());
    let nav = |p: &mut Painter, rect: Rect, icon: Icon, enabled: bool, hov: bool| {
        let fg = if enabled { p.t.text } else { p.t.text_faint };
        p.icon_button(rect, icon, fg, hov && enabled, 20.0, 1.8);
    };
    nav(&mut p, layout.back, Icon::Back, can_back, state.hover == ChromeClick::Back);
    nav(&mut p, layout.forward, Icon::Forward, can_fwd, state.hover == ChromeClick::Forward);
    nav(
        &mut p,
        layout.reload,
        if loading { Icon::Close } else { Icon::Reload },
        true,
        state.hover == ChromeClick::Reload,
    );

    // Omnibox
    let omni = layout.omnibox;
    let focused = state.omnibox_focused;
    let omni_bg = if focused || state.hover == ChromeClick::Omnibox || state.hover == ChromeClick::SecurityChip {
        t.omnibox_hover
    } else {
        t.omnibox
    };
    p.rect(omni, omni_bg, omni.height / 2.0);
    if focused {
        p.border(omni, t.accent, omni.height / 2.0, u(2.0));
    } else {
        p.border(omni, t.divider, omni.height / 2.0, hair);
    }

    // Security chip
    let sec = security_of(&active_url);
    let chip = layout.chip;
    if state.hover == ChromeClick::SecurityChip {
        p.rect(chip, t.hover, chip.height / 2.0);
    }
    let chip_icon = r(chip.x + (u(26.0) - u(14.0)) / 2.0, chip.y + (chip.height - u(14.0)) / 2.0, u(14.0), u(14.0));
    match sec {
        Security::Internal => {
            p.favicon(r(chip_icon.x - u(1.0), chip_icon.y - u(1.0), u(16.0), u(16.0)), "kestrel://");
        }
        Security::Secure => p.icon(Icon::Lock, chip_icon, t.text_dim, u(1.6)),
        Security::Insecure => {
            p.icon(Icon::Info, chip_icon, t.warning, u(1.6));
            p.label("Not secure", chip.x + u(26.0), chip.y + chip.height / 2.0, t.warning, u(12.0), false);
        }
        Security::Other => p.icon(Icon::Globe, chip_icon, t.text_dim, u(1.6)),
    }

    // URL text
    let text_x = chip.x + chip.width + u(6.0);
    let text_right = layout.shield.x - u(8.0);
    let max_w = (text_right - text_x).max(0.0);
    let cy = omni.y + omni.height / 2.0;
    let size = u(13.5);
    if focused {
        let chars: Vec<char> = address_text.chars().collect();
        let cursor = state.cursor.min(chars.len());
        let (start, shown) = omnibox_view(&chars, cursor, size, max_w - u(4.0));
        let prefix_w = |upto: usize| -> f32 {
            let upto = upto.clamp(start, start + shown.chars().count());
            let pre: String = chars[start..upto].iter().collect();
            txt::measure(&pre, size, false)
        };
        if let Some((a, b)) = state.selection {
            let xa = text_x + prefix_w(a.max(start));
            let xb = text_x + prefix_w(b);
            if xb > xa {
                p.rect(r(xa, cy - u(10.0), xb - xa, u(20.0)), t.accent_soft, u(2.0));
            }
        }
        p.label(&shown, text_x, cy, t.text, size, false);
        let blink_on = ((state.time * 1.6) as i64) % 2 == 0 || state.selection.is_some();
        if blink_on {
            p.rect(r(text_x + prefix_w(cursor), cy - u(9.0), u(1.5).max(1.0), u(18.0)), t.accent, 0.0);
        }
    } else if matches!(active_url.trim(), "kestrel://newtab" | "about:blank" | "") {
        p.label("Search or enter address", text_x, cy, t.text_dim, size, false);
    } else {
        let mut x = text_x;
        let mut remaining = max_w;
        for (seg, color) in display_segments(&active_url, &t) {
            if remaining <= u(8.0) {
                break;
            }
            let shown = txt::ellipsize(&seg, size, false, remaining);
            let w = txt::measure(&shown, size, false);
            p.label(&shown, x, cy, color, size, false);
            x += w;
            remaining -= w;
        }
    }

    // Bookmark star + tracker shield
    let star_hot = state.hover == ChromeClick::BookmarkToggle;
    if is_bookmarked {
        p.icon_button(layout.star, Icon::StarFilled, t.warning, star_hot, 17.0, 1.6);
    } else {
        p.icon_button(layout.star, Icon::Star, t.text_dim, star_hot, 17.0, 1.6);
    }

    let sh = layout.shield;
    let shield_hot = state.hover == ChromeClick::ShieldToggle;
    if blocked_trackers > 0 {
        p.rect(sh, if shield_hot { theme::hex_a(0x34d399, 0.26) } else { theme::hex_a(0x34d399, 0.16) }, sh.height / 2.0);
        let ic = r(sh.x + u(7.0), sh.y + (sh.height - u(16.0)) / 2.0, u(16.0), u(16.0));
        p.icon(Icon::ShieldCheck, ic, t.success, u(1.6));
        p.label(&blocked_trackers.to_string(), sh.x + u(26.0), sh.y + sh.height / 2.0, t.success, u(11.5), true);
    } else {
        p.icon_button(sh, Icon::ShieldCheck, t.text_dim, shield_hot, 17.0, 1.6);
    }

    // Menu button
    p.icon_button(
        layout.menu_btn,
        Icon::More,
        t.text,
        state.hover == ChromeClick::MenuButton || state.menu_open,
        20.0,
        1.8,
    );

    // ── 3. Bookmarks bar ────────────────────────────────────────────────────
    if state.show_bookmarks_bar {
        if layout.bookmark_chips.is_empty() {
            p.label(
                "Press Ctrl+D to bookmark a page",
                u(14.0),
                layout.bookmarks_y + layout.bookmarks_h / 2.0,
                t.text_faint,
                u(12.0),
                false,
            );
        }
        for (rect, idx) in &layout.bookmark_chips {
            let bm = &bookmarks.items[*idx];
            let hot = matches!(&state.hover, ChromeClick::BookmarkUrl(url) if *url == bm.url);
            if hot {
                p.rect(*rect, t.hover, u(6.0));
            }
            let cy = rect.y + rect.height / 2.0;
            p.favicon(r(rect.x + u(8.0), cy - u(7.0), u(14.0), u(14.0)), &bm.url);
            let size = u(12.5);
            let label_x = rect.x + u(8.0) + u(14.0) + u(6.0);
            let shown = txt::ellipsize(&bm.title, size, false, rect.width - (label_x - rect.x) - u(8.0));
            p.label(&shown, label_x, cy, if hot { t.text } else { t.text_dim }, size, false);
        }
    }

    // Bottom edge: hairline + a short soft shadow onto the page.
    p.rect(r(0.0, layout.total_h - hair, width, hair), t.divider, 0.0);
    for i in 0..5 {
        let a = 0.20 * (1.0 - i as f32 / 5.0).powi(2);
        p.rect(r(0.0, layout.total_h + i as f32 * hair, width, hair), Color::new(0.0, 0.0, 0.0, a), 0.0);
    }

    // Indeterminate progress bar while the active tab loads.
    if loading {
        let bar_h = u(2.0).max(2.0);
        let seg = width * 0.30;
        let x = ((state.time * 0.9) % 1.4 - 0.3) * width;
        let x0 = x.max(0.0);
        let x1 = (x + seg).min(width);
        if x1 > x0 {
            p.rect(r(x0, layout.total_h - bar_h, x1 - x0, bar_h), t.accent, 0.0);
        }
    }

    // ── 4. Popups (own overlay layer so they cover the chrome's text) ───────
    if layout.sugg_panel.is_some() || layout.menu_panel.is_some() {
        p.cmds.push(PaintCommand::BeginOverlay);
    }

    if let Some(panel) = layout.sugg_panel {
        p.shadow(panel, u(14.0), u(16.0), u(6.0));
        p.rect(panel, t.panel, u(14.0));
        p.border(panel, t.panel_border, u(14.0), hair);
        for (i, (row, sg)) in layout.sugg_rows.iter().zip(state.suggestions.iter()).enumerate() {
            let selected = i == state.suggestion_index;
            let hot = state.hover == ChromeClick::Suggestion(i);
            if selected {
                p.rect(*row, t.accent_soft, u(9.0));
            } else if hot {
                p.rect(*row, t.hover, u(9.0));
            }
            let cy = row.y + row.height / 2.0;
            let icon = match sg.kind {
                SuggestionKind::Search => Icon::Search,
                SuggestionKind::Site => Icon::Globe,
            };
            p.icon(icon, r(row.x + u(12.0), cy - u(8.0), u(16.0), u(16.0)), t.text_dim, u(1.6));
            let size = u(13.5);
            let tx = row.x + u(40.0);
            let right = row.x + row.width - u(12.0);
            let title = txt::ellipsize(&sg.title, size, false, (right - tx) * 0.62);
            let tw = txt::measure(&title, size, false);
            p.label(&title, tx, cy, t.text, size, false);
            let dx = tx + tw + u(12.0);
            let detail = txt::ellipsize(&sg.detail, u(12.0), false, right - dx);
            p.label(&detail, dx, cy, t.text_dim, u(12.0), false);
        }
    }

    if let Some(panel) = layout.menu_panel {
        p.shadow(panel, u(12.0), u(18.0), u(6.0));
        p.rect(panel, t.panel, u(12.0));
        p.border(panel, t.panel_border, u(12.0), hair);
        for (idx, (row, action)) in layout.menu_items.iter().enumerate() {
            let entry = &MENU[idx];
            if entry.separator_before {
                p.rect(r(panel.x + u(10.0), row.y - u(5.0), panel.width - u(20.0), hair), t.divider, 0.0);
            }
            let hot = state.hover == ChromeClick::MenuItem(*action);
            if hot {
                p.rect(*row, t.hover, u(8.0));
            }
            let cy = row.y + row.height / 2.0;
            let icon_rect = r(row.x + u(10.0), cy - u(8.0), u(16.0), u(16.0));
            if *action == MenuAction::ToggleBookmarksBar {
                if state.show_bookmarks_bar {
                    p.icon(Icon::Check, icon_rect, t.accent, u(1.8));
                }
            } else {
                p.icon(entry.icon, icon_rect, t.text_dim, u(1.6));
            }
            p.label(entry.label, row.x + u(38.0), cy, t.text, u(13.5), false);
            if !entry.shortcut.is_empty() {
                let size = u(12.0);
                let w = txt::measure(entry.shortcut, size, false);
                p.label(entry.shortcut, row.x + row.width - u(12.0) - w, cy, t.text_faint, size, false);
            }
        }
    }

    p.cmds
}

/// Paints the right-click menu natively (replaces the old in-page HTML menu).
pub fn build_context_menu_display_list(
    menu: &ContextMenu,
    scale: f32,
    mouse: (f32, f32),
) -> Vec<PaintCommand> {
    if !menu.is_visible {
        return Vec::new();
    }
    let s = scale.max(0.5);
    let u = |v: f32| v * s;
    let t = theme::dark();
    let mut p = Painter { cmds: Vec::new(), t, s };
    let hair = s.max(1.0).round();

    p.cmds.push(PaintCommand::BeginOverlay);
    let (w, h) = menu.size(s);
    let panel = r(menu.x, menu.y, w, h);
    p.shadow(panel, u(10.0), u(16.0), u(5.0));
    p.rect(panel, t.panel, u(10.0));
    p.border(panel, t.panel_border, u(10.0), hair);

    let hovered = menu.get_item_at_click_scaled(mouse.0, mouse.1, s).map(|s| s.to_string());
    let item_h = ContextMenu::ITEM_HEIGHT * s;
    for (i, item) in menu.items.iter().enumerate() {
        let row = r(menu.x + u(4.0), menu.y + i as f32 * item_h + u(3.0), w - u(8.0), item_h - u(6.0));
        if hovered.as_deref() == Some(item.as_str()) {
            p.rect(row, t.hover_strong, u(6.0));
        }
        p.label(item, row.x + u(10.0), row.y + row.height / 2.0, t.text, u(13.0), false);
    }
    p.cmds
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(tabs: usize) -> (TabManager, BookmarkManager, ChromeState) {
        let mut mgr = TabManager::new();
        for i in 1..tabs {
            mgr.new_tab(&format!("Tab {i}"), "https://example.com");
        }
        (mgr, BookmarkManager::new(), ChromeState::default())
    }

    #[test]
    fn layout_total_height_matches_sections() {
        let (tabs, bm, mut st) = fixture(1);
        let l = ChromeLayout::compute(1200.0, 1.0, &tabs, &bm, &st, 0);
        assert_eq!(l.total_h, TAB_BAR_HEIGHT + TOOLBAR_HEIGHT + BOOKMARKS_BAR_HEIGHT);
        st.show_bookmarks_bar = false;
        let l = ChromeLayout::compute(1200.0, 1.0, &tabs, &bm, &st, 0);
        assert_eq!(l.total_h, TAB_BAR_HEIGHT + TOOLBAR_HEIGHT);
    }

    #[test]
    fn layout_scales_with_dpi() {
        let (tabs, bm, st) = fixture(2);
        let a = ChromeLayout::compute(1200.0, 1.0, &tabs, &bm, &st, 0);
        let b = ChromeLayout::compute(2400.0, 2.0, &tabs, &bm, &st, 0);
        assert!((b.total_h - a.total_h * 2.0).abs() < 0.01);
        assert!((b.back.width - a.back.width * 2.0).abs() < 0.01);
    }

    #[test]
    fn tabs_shrink_to_fit_and_never_overlap_new_tab_button() {
        let (tabs, bm, st) = fixture(20);
        let l = ChromeLayout::compute(1000.0, 1.0, &tabs, &bm, &st, 0);
        let first = &l.tabs[0].rect;
        assert!(first.width >= 76.0 && first.width < 240.0);
        assert!(l.new_tab.x + l.new_tab.width <= 1000.0);
    }

    #[test]
    fn hit_test_finds_every_control_at_its_own_center() {
        let (tabs, bm, st) = fixture(3);
        let l = ChromeLayout::compute(1200.0, 1.0, &tabs, &bm, &st, 0);
        let c = |rect: &Rect| (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);

        let (x, y) = c(&l.back);
        assert_eq!(hit_test_chrome(x, y, &l, &bm), ChromeClick::Back);
        let (x, y) = c(&l.forward);
        assert_eq!(hit_test_chrome(x, y, &l, &bm), ChromeClick::Forward);
        let (x, y) = c(&l.reload);
        assert_eq!(hit_test_chrome(x, y, &l, &bm), ChromeClick::Reload);
        let (x, y) = c(&l.star);
        assert_eq!(hit_test_chrome(x, y, &l, &bm), ChromeClick::BookmarkToggle);
        let (x, y) = c(&l.shield);
        assert_eq!(hit_test_chrome(x, y, &l, &bm), ChromeClick::ShieldToggle);
        let (x, y) = c(&l.menu_btn);
        assert_eq!(hit_test_chrome(x, y, &l, &bm), ChromeClick::MenuButton);
        let (x, y) = c(&l.new_tab);
        assert_eq!(hit_test_chrome(x, y, &l, &bm), ChromeClick::NewTab);
        let (x, y) = c(&l.omnibox);
        assert_eq!(hit_test_chrome(x, y, &l, &bm), ChromeClick::Omnibox);
        for slot in &l.tabs {
            let (x, y) = c(&slot.rect);
            assert_eq!(hit_test_chrome(x, y, &l, &bm), ChromeClick::Tab(slot.index));
            let (x, y) = c(&slot.close);
            assert_eq!(hit_test_chrome(x, y, &l, &bm), ChromeClick::CloseTab(slot.index));
        }
        let (rect, idx) = &l.bookmark_chips[0];
        let (x, y) = c(rect);
        assert_eq!(
            hit_test_chrome(x, y, &l, &bm),
            ChromeClick::BookmarkUrl(bm.items[*idx].url.clone())
        );
    }

    #[test]
    fn page_area_is_not_chrome() {
        let (tabs, bm, st) = fixture(1);
        let l = ChromeLayout::compute(1200.0, 1.0, &tabs, &bm, &st, 0);
        assert_eq!(hit_test_chrome(400.0, l.total_h + 5.0, &l, &bm), ChromeClick::None);
    }

    #[test]
    fn open_menu_captures_clicks_and_hits_items() {
        let (tabs, bm, mut st) = fixture(1);
        st.menu_open = true;
        let l = ChromeLayout::compute(1200.0, 1.0, &tabs, &bm, &st, 0);
        assert_eq!(l.menu_items.len(), MENU.len());
        let (rect, action) = &l.menu_items[1];
        let (x, y) = (rect.x + 20.0, rect.y + rect.height / 2.0);
        assert_eq!(hit_test_chrome(x, y, &l, &bm), ChromeClick::MenuItem(*action));
        // Panel padding swallows the click instead of falling through to the page.
        let panel = l.menu_panel.unwrap();
        assert_eq!(
            hit_test_chrome(panel.x + 2.0, panel.y + 2.0, &l, &bm),
            ChromeClick::Overlay
        );
    }

    #[test]
    fn suggestions_panel_only_while_focused() {
        let (tabs, bm, mut st) = fixture(1);
        st.suggestions = vec![Suggestion {
            kind: SuggestionKind::Search,
            title: "rust".into(),
            detail: "Search".into(),
            target: "rust".into(),
        }];
        let l = ChromeLayout::compute(1200.0, 1.0, &tabs, &bm, &st, 0);
        assert!(l.sugg_panel.is_none());
        st.omnibox_focused = true;
        let l = ChromeLayout::compute(1200.0, 1.0, &tabs, &bm, &st, 0);
        assert!(l.sugg_panel.is_some());
        let row = &l.sugg_rows[0];
        assert_eq!(
            hit_test_chrome(row.x + 10.0, row.y + 10.0, &l, &bm),
            ChromeClick::Suggestion(0)
        );
    }

    #[test]
    fn display_list_has_overlay_markers_and_survives_unicode_titles() {
        let (mut tabs, bm, mut st) = fixture(2);
        tabs.tabs[1].title = "বাংলা ভাষায় একটি অনেক লম্বা শিরোনাম 日本語のタイトル".to_string();
        st.menu_open = true;
        let l = ChromeLayout::compute(900.0, 1.0, &tabs, &bm, &st, 7);
        let cmds = build_chrome_display_list(&l, &tabs, &st, "kestrel://newtab", false, 7, &bm);
        let overlays = cmds.iter().filter(|c| matches!(c, PaintCommand::BeginOverlay)).count();
        assert_eq!(overlays, 2); // chrome + popups
        assert!(cmds.iter().any(|c| matches!(c, PaintCommand::DrawIcon { icon: Icon::More, .. })));
    }

    #[test]
    fn security_classification() {
        assert_eq!(security_of("https://a.com"), Security::Secure);
        assert_eq!(security_of("http://a.com"), Security::Insecure);
        assert_eq!(security_of("kestrel://newtab"), Security::Internal);
        assert_eq!(security_of("ftp://a.com"), Security::Other);
    }

    #[test]
    fn display_segments_dim_scheme_and_path() {
        let t = theme::dark();
        let seg = display_segments("https://www.example.com/docs/page", &t);
        assert_eq!(seg[0].0, "example.com");
        assert_eq!(seg[1].0, "/docs/page");
        let seg = display_segments("https://example.com/", &t);
        assert_eq!(seg.len(), 1);
    }
}

/// The visible slice of the omnibox text while editing: scrolls horizontally so
/// the caret stays in view. Returns (first visible char index, visible text).
pub fn omnibox_view(chars: &[char], cursor: usize, size: f32, max_w: f32) -> (usize, String) {
    let mut start = 0usize;
    while start < cursor {
        let pre: String = chars[start..cursor].iter().collect();
        if txt::measure(&pre, size, false) <= max_w - size * 0.5 {
            break;
        }
        start += 1;
    }
    let tail: String = chars[start..].iter().collect();
    // Clip the tail without adding an ellipsis (the caret math assumes 1:1 chars).
    let mut out = String::new();
    for c in tail.chars() {
        out.push(c);
        if txt::measure(&out, size, false) > max_w {
            out.pop();
            break;
        }
    }
    (start, out)
}

/// Where omnibox text starts (x) for the current layout.
pub fn omnibox_text_x(layout: &ChromeLayout) -> f32 {
    layout.chip.x + layout.chip.width + 6.0 * layout.scale
}

/// Maps a mouse x position to a char index in the (focused) omnibox text.
pub fn omnibox_char_at(layout: &ChromeLayout, text: &str, cursor: usize, x: f32) -> usize {
    let s = layout.scale;
    let size = 13.5 * s;
    let max_w = (layout.shield.x - 8.0 * s - omnibox_text_x(layout)).max(0.0);
    let chars: Vec<char> = text.chars().collect();
    let (start, shown) = omnibox_view(&chars, cursor.min(chars.len()), size, max_w - 4.0 * s);
    let rel = x - omnibox_text_x(layout);
    let n = shown.chars().count();
    let mut best = start;
    let mut best_d = f32::MAX;
    for i in 0..=n {
        let pre: String = chars[start..start + i].iter().collect();
        let d = (txt::measure(&pre, size, false) - rel).abs();
        if d < best_d {
            best_d = d;
            best = start + i;
        }
    }
    best
}
