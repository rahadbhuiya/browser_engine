mod clipboard;
mod css;
mod dom;
mod html;
mod js;
mod layout;
mod net;
mod paint;
mod render;
mod security;
mod style;
mod ui;

use css::{CssParser, CssTokenizer};
use dom::build_dom;
use html::Tokenizer;
use layout::{build_layout_tree, layout_tree};
use render::RenderState;
use style::compute_styles;

pub fn fetch_and_render_page(url_str: &str) -> (dom::Dom, Vec<paint::PaintCommand>) {
    let resolved_url = net::format_url_or_search_query(url_str);
    let is_live_page = resolved_url.starts_with("http://") || resolved_url.starts_with("https://");

    let html_content = if is_live_page {
        match net::fetch(&resolved_url) {
            Ok(resp) => resp.body_as_string(),
            Err(e) => format!("<html><body><h1>Fetch Error</h1><p>{}</p></body></html>", e),
        }
    } else {
        r#"<div class="page"><h1 class="title">Secure Browser Engine</h1><p>Type a search query or URL and press Enter to search!</p></div>"#.to_string()
    };

    let dom_tree = dom::build_dom(html::Tokenizer::new(&html_content).tokenize());

    // Collect CSS from page styles and external stylesheets.
    let mut css_source = String::new();

    // 1. Inline <style> element contents.
    css_source.push_str(&collect_inline_styles(&dom_tree));

    // 2. External stylesheets discovered via <link rel="stylesheet">.
    if is_live_page {
        let discovered = net::discover_resources(&dom_tree, &resolved_url);
        for sheet_url in discovered.stylesheets {
            match net::fetch(&sheet_url) {
                Ok(resp) => {
                    css_source.push('\n');
                    css_source.push_str(&resp.body_as_string());
                }
                Err(e) => {
                    eprintln!("Warning: failed to fetch stylesheet {}: {}", sheet_url, e);
                }
            }
        }
    } else {
        css_source.push_str(
            r#".page { width: 100%; margin: 0; padding: 16px; } .title { color: #38bdf8; }"#,
        );
    }

    // Baseline so a page that ships zero CSS still isn't completely bare;
    // real page CSS is always concatenated *before* this so it always wins
    // under source-order rules for equal specificity.
    if css_source.trim().is_empty() {
        css_source.push_str("body { color: #333; }");
    }

    let mut stylesheet = css::default_user_agent_stylesheet();
    let author_stylesheet =
        css::CssParser::new(css::CssTokenizer::new(&css_source).tokenize()).parse();
    stylesheet.rules.extend(author_stylesheet.rules);
    let styles = style::compute_styles(&dom_tree, &stylesheet);

    let display_list = if let Some(mut layout_root) =
        layout::build_layout_tree(&dom_tree, &styles, dom_tree.root)
    {
        layout::layout_tree(&mut layout_root, 800.0, &styles);
        paint::build_display_list(&layout_root, &styles)
    } else {
        vec![]
    };

    (dom_tree, display_list)
}

/// Walks the DOM collecting the text content of every `<style>` element,
/// in document order, joined with newlines so cascade source-order between
/// multiple `<style>` blocks is preserved.
fn collect_inline_styles(dom: &dom::Dom) -> String {
    let mut out = String::new();
    for node in &dom.nodes {
        if let dom::NodeType::Element(elem) = &node.node_type {
            if elem.tag.eq_ignore_ascii_case("style") {
                for &child_idx in &node.children {
                    if let dom::NodeType::Text(text) = &dom.nodes[child_idx].node_type {
                        out.push_str(text);
                        out.push('\n');
                    }
                }
            }
        }
    }
    out
}

/// Long-lived services shared by every navigation.
struct Services {
    images: net::AsyncImagePipeline,
    loader: net::PageLoader,
}

fn navigate_tab(
    tab_manager: &mut ui::TabManager,
    address_bar: &mut ui::AddressBar,
    window: &std::sync::Arc<winit::window::Window>,
    target_url: &str,
    is_new: bool,
    services: &Services,
) {
    let resolved_url = net::format_url_or_search_query(target_url);
    address_bar.set_text(&resolved_url);

    let is_live_page = resolved_url.starts_with("http://") || resolved_url.starts_with("https://");
    if is_live_page {
        // Fetch in the background: the current page stays visible and interactive
        // (like every real browser) until the new one commits.
        let tab_id = tab_manager.active_tab().id;
        let win = std::sync::Arc::clone(window);
        let token = services
            .loader
            .start(tab_id, &resolved_url, is_new, move || win.request_redraw());
        tab_manager.active_tab_mut().loading = Some(ui::tab::PendingLoad {
            token,
            url: resolved_url,
            is_new,
        });
        window.request_redraw();
        return;
    }

    let bm = ui::BookmarkManager::load_from_disk(&ui::BookmarkManager::default_storage_path())
        .unwrap_or_else(|_| ui::BookmarkManager::new());
    let (title, body) = ui::render_internal_page(&resolved_url, &bm, &tab_manager.active_tab().history)
        .unwrap_or_else(|| {
            (
                "Kestrel".to_string(),
                ui::render_internal_page("kestrel://newtab", &bm, &tab_manager.active_tab().history)
                    .unwrap()
                    .1,
            )
        });
    window.set_title(&format!("{} - Kestrel", title));
    let tab = tab_manager.active_tab_mut();
    tab.loading = None; // internal pages supersede any pending fetch
    commit_page(tab, &title, &resolved_url, &body, is_new);
    window.request_redraw();
}

fn commit_page(tab: &mut ui::Tab, title: &str, url: &str, body: &str, is_new: bool) {
    if is_new {
        tab.navigate_to(title, url, body);
    } else {
        tab.title = title.to_string();
        tab.url = url.to_string();
        tab.page_body = body.to_string();
        tab.scroll_y = 0.0;
        tab.target_scroll_y = 0.0;
        tab.scroll_velocity = 0.0;
    }
}

/// Applies finished background loads. Results whose token no longer matches the
/// tab's pending load (stopped, superseded or tab closed) are silently dropped.
fn apply_finished_loads(
    tab_manager: &mut ui::TabManager,
    address_bar: &mut ui::AddressBar,
    window: &std::sync::Arc<winit::window::Window>,
    services: &Services,
) -> bool {
    let mut changed = false;
    for page in services.loader.drain() {
        let active_id = tab_manager.active_tab().id;
        let Some(tab) = tab_manager.tabs.iter_mut().find(|t| t.id == page.tab_id) else {
            continue;
        };
        if tab.loading.as_ref().map(|l| l.token) != Some(page.token) {
            continue;
        }
        tab.loading = None;
        commit_page(tab, &page.title, &page.url, &page.body, page.is_new);
        changed = true;
        for img_url in &page.images {
            let win = std::sync::Arc::clone(window);
            services.images.queue_fetch(img_url, move || win.request_redraw());
        }
        if page.tab_id == active_id {
            if !address_bar.is_focused {
                address_bar.set_text(&page.url);
            }
            window.set_title(&format!("{} - Kestrel", page.title));
        }
    }
    changed
}

/// Cancels the active tab's pending load and restores the omnibox.
fn stop_loading(tab_manager: &mut ui::TabManager, address_bar: &mut ui::AddressBar) -> bool {
    let tab = tab_manager.active_tab_mut();
    if tab.loading.take().is_some() {
        let url = tab.url.clone();
        address_bar.set_text(&url);
        true
    } else {
        false
    }
}

/// Mirrors the active tab into the OS window title and the omnibox text.
fn sync_tab_ui(
    tab_manager: &ui::TabManager,
    address_bar: &mut ui::AddressBar,
    window: &std::sync::Arc<winit::window::Window>,
) {
    let tab = tab_manager.active_tab();
    address_bar.set_text(&tab.url);
    window.set_title(&format!("{} - Kestrel", tab.title));
    window.request_redraw();
}

/// Focuses the omnibox the way browsers do: a blank tab starts empty, anything
/// else starts with the full address selected so typing replaces it.
fn focus_omnibox(address_bar: &mut ui::AddressBar, url: &str) {
    if matches!(url.trim(), "kestrel://newtab" | "about:blank" | "") {
        address_bar.url_text.clear();
        address_bar.is_focused = true;
        address_bar.cursor = 0;
        address_bar.anchor = None;
    } else {
        address_bar.url_text = url.to_string();
        address_bar.focus_select_all();
    }
}

#[cfg(not(test))]
fn main() {
    println!("=== Kestrel Browser (Exploidus) ===");
    println!("Starting GPU-accelerated window...");

    use std::sync::Arc;
    use winit::{
        event::{Event, MouseScrollDelta, WindowEvent},
        event_loop::EventLoop,
        keyboard::{Key, NamedKey},
        window::{CursorIcon, WindowBuilder},
    };

    let event_loop = EventLoop::new().unwrap();
    let window = Arc::new(
        WindowBuilder::new()
            .with_title("Kestrel")
            .with_inner_size(winit::dpi::LogicalSize::new(1180.0, 760.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(640.0, 420.0))
            .with_theme(Some(winit::window::Theme::Dark))
            .build(&event_loop)
            .unwrap(),
    );

    let mut state = pollster::block_on(RenderState::new(window.clone()));
    let mut address_bar = ui::AddressBar::new("kestrel://newtab");
    let mut tab_manager = ui::TabManager::new();
    let mut bookmark_manager =
        ui::BookmarkManager::load_from_disk(&ui::BookmarkManager::default_storage_path())
            .unwrap_or_else(|_| ui::BookmarkManager::new());
    let cookie_jar = net::CookieJar::load_from_disk(&net::CookieJar::default_storage_path())
        .unwrap_or_else(|_| net::CookieJar::new());
    let mut tracker_blocker = security::TrackerBlocker::new();
    let mut privacy_dashboard = security::PrivacyDashboard::new();
    let download_manager = net::DownloadManager::new();
    let mut context_menu = ui::ContextMenu::new();
    let mut devtools = ui::DevTools::new();
    let _navbar = ui::NavBar::new();
    let image_pipeline = net::AsyncImagePipeline::new();
    let services = Services {
        images: image_pipeline.clone(),
        loader: net::PageLoader::new(),
    };
    let start_time = std::time::Instant::now();
    let mut modifiers_state = winit::keyboard::ModifiersState::default();
    let mut mouse_pos = (0.0f32, 0.0f32);
    let mut omnibox_drag = false;
    let mut current_layout_root: Option<layout::LayoutBox> = None;
    // Total rendered document height in pixels (updated each RedrawRequested).
    let mut document_height: f32 = 0.0;
    let mut chrome = ui::ChromeState::default();

    // Syncs interaction state from the address bar, then computes chrome geometry.
    // Painting and hit-testing both go through this so they always agree.
    macro_rules! chrome_layout {
        () => {{
            chrome.omnibox_focused = address_bar.is_focused;
            chrome.cursor = address_bar.cursor;
            chrome.selection = address_bar.selection();
            chrome.suggestions = if address_bar.is_focused {
                address_bar.suggestion_items()
            } else {
                Vec::new()
            };
            if chrome.suggestion_index >= chrome.suggestions.len() {
                chrome.suggestion_index = 0;
            }
            ui::ChromeLayout::compute(
                state.size.width as f32,
                state.window.scale_factor() as f32,
                &tab_manager,
                &bookmark_manager,
                &chrome,
                tracker_blocker.total_blocked(),
            )
        }};
    }

    event_loop.run(move |event, elwt| {
        match event {
            Event::WindowEvent { window_id, event } if window_id == state.window.id() => {
                match event {
                    WindowEvent::CloseRequested => {
                        cookie_jar.clear_session_cookies();
                        let _ = cookie_jar.save_to_disk(&net::CookieJar::default_storage_path());
                        let _ = bookmark_manager.save_to_disk(&ui::BookmarkManager::default_storage_path());
                        println!("Session & bookmarks saved to disk. Clean shutdown.");
                        elwt.exit();
                    }
                    WindowEvent::Resized(physical_size) => {
                        state.resize(physical_size);
                        state.window.request_redraw();
                    }
                    WindowEvent::ScaleFactorChanged { .. } => {
                        state.resize(state.window.inner_size());
                        state.window.request_redraw();
                    }
                    WindowEvent::ModifiersChanged(m) => {
                        modifiers_state = m.state();
                    }
                    WindowEvent::CursorMoved { position, .. } => {
                        mouse_pos = (position.x as f32, position.y as f32);
                        let (mx, my) = mouse_pos;
                        let layout = chrome_layout!();
                        if omnibox_drag && address_bar.is_focused {
                            let pos = ui::omnibox_char_at(&layout, &address_bar.url_text, address_bar.cursor, mx);
                            address_bar.set_cursor(pos, true);
                            state.window.request_redraw();
                        }
                        let hit = if context_menu.is_visible {
                            ui::ChromeClick::None
                        } else {
                            ui::hit_test_chrome(mx, my, &layout, &bookmark_manager)
                        };

                        let over_link = !context_menu.is_visible
                            && hit == ui::ChromeClick::None
                            && my > layout.total_h
                            && current_layout_root.as_ref().map_or(false, |l| {
                                l.hit_test_link(mx, (my - layout.total_h) + tab_manager.active_tab().scroll_y).is_some()
                            });
                        state.window.set_cursor_icon(if hit == ui::ChromeClick::Omnibox {
                            CursorIcon::Text
                        } else if over_link || ui::is_clickable(&hit) {
                            CursorIcon::Pointer
                        } else {
                            CursorIcon::Default
                        });

                        if hit != chrome.hover || context_menu.is_visible {
                            chrome.hover = hit;
                            state.window.request_redraw();
                        }
                    }
                    WindowEvent::CursorLeft { .. } => {
                        if chrome.hover != ui::ChromeClick::None {
                            chrome.hover = ui::ChromeClick::None;
                            state.window.request_redraw();
                        }
                    }
                    WindowEvent::MouseWheel { delta, .. } => {
                        // Convert raw wheel delta to pixels.
                        // LineDelta: multiply by a comfortable line-height (40 px/line).
                        // PixelDelta: use the physical y component directly.
                        let delta_y = match delta {
                            MouseScrollDelta::LineDelta(_, rows) => rows * 40.0,
                            MouseScrollDelta::PixelDelta(pos) => pos.y as f32,
                        };
                        let layout = chrome_layout!();
                        let viewport_h = (state.size.height as f32 - layout.total_h).max(100.0);
                        let max_scroll = (document_height - viewport_h).max(0.0);
                        tab_manager.active_tab_mut().apply_wheel_delta(delta_y, max_scroll);
                        state.window.request_redraw();
                    }
                    WindowEvent::MouseInput { state: element_state, button, .. } => {
                        if element_state == winit::event::ElementState::Released {
                            omnibox_drag = false;
                        }
                        if element_state == winit::event::ElementState::Pressed {
                            let (mx, my) = mouse_pos;
                            let scale = state.window.scale_factor() as f32;
                            if button == winit::event::MouseButton::Right {
                                chrome.menu_open = false;
                                if address_bar.is_focused {
                                    let url = tab_manager.active_tab().url.clone();
                                    address_bar.set_text(&url);
                                }
                                let (w, h) = context_menu.size(scale);
                                let cx = mx.min(state.size.width as f32 - w - 6.0).max(0.0);
                                let cy = my.min(state.size.height as f32 - h - 6.0).max(0.0);
                                context_menu.show(cx, cy);
                                state.window.request_redraw();
                            } else if button == winit::event::MouseButton::Left {
                                if context_menu.is_visible {
                                    if let Some(item) = context_menu.get_item_at_click_scaled(mx, my, scale) {
                                        match item {
                                            "Back" => {
                                                if let Some(prev) = tab_manager.active_tab_mut().history.go_back() {
                                                    navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &prev, false, &services);
                                                }
                                            }
                                            "Forward" => {
                                                if let Some(next) = tab_manager.active_tab_mut().history.go_forward() {
                                                    navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &next, false, &services);
                                                }
                                            }
                                            "Reload" => {
                                                let target = tab_manager.active_tab().url.clone();
                                                println!("Reloading: {}", target);
                                                navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &target, false, &services);
                                            }
                                            "Copy URL" => {
                                                clipboard::set_text(&tab_manager.active_tab().url);
                                            }
                                            "Inspect Element" => {
                                                devtools.open();
                                                println!("\n=== DEVTOOLS: Inspect Element Activated ===");
                                            }
                                            _ => {}
                                        }
                                    }
                                    context_menu.hide();
                                    state.window.request_redraw();
                                } else {
                                    let layout = chrome_layout!();
                                    let hit = ui::hit_test_chrome(mx, my, &layout, &bookmark_manager);

                                    // Clicking away dismisses the menu and the omnibox.
                                    if chrome.menu_open
                                        && !matches!(hit, ui::ChromeClick::MenuItem(_) | ui::ChromeClick::MenuButton | ui::ChromeClick::Overlay)
                                    {
                                        chrome.menu_open = false;
                                        state.window.request_redraw();
                                    }
                                    if address_bar.is_focused
                                        && !matches!(hit, ui::ChromeClick::Omnibox | ui::ChromeClick::SecurityChip | ui::ChromeClick::Suggestion(_) | ui::ChromeClick::Overlay)
                                    {
                                        let url = tab_manager.active_tab().url.clone();
                                        address_bar.set_text(&url);
                                        state.window.request_redraw();
                                    }

                                    match hit {
                                        ui::ChromeClick::Tab(idx) => {
                                            tab_manager.switch_tab(idx);
                                            sync_tab_ui(&tab_manager, &mut address_bar, &state.window);
                                        }
                                        ui::ChromeClick::CloseTab(close_idx) => {
                                            println!("Closing tab: {}", close_idx);
                                            tab_manager.close_tab(close_idx);
                                            sync_tab_ui(&tab_manager, &mut address_bar, &state.window);
                                        }
                                        ui::ChromeClick::NewTab => {
                                            println!("Opening new tab");
                                            tab_manager.new_tab("New Tab", "kestrel://newtab");
                                            sync_tab_ui(&tab_manager, &mut address_bar, &state.window);
                                            focus_omnibox(&mut address_bar, "kestrel://newtab");
                                        }
                                        ui::ChromeClick::Back => {
                                            if let Some(prev) = tab_manager.active_tab_mut().history.go_back() {
                                                println!("Back button clicked: {}", prev);
                                                navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &prev, false, &services);
                                            }
                                        }
                                        ui::ChromeClick::Forward => {
                                            if let Some(next) = tab_manager.active_tab_mut().history.go_forward() {
                                                println!("Forward button clicked: {}", next);
                                                navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &next, false, &services);
                                            }
                                        }
                                        ui::ChromeClick::Reload => {
                                            if stop_loading(&mut tab_manager, &mut address_bar) {
                                                state.window.request_redraw();
                                            } else {
                                            let current_url = tab_manager.active_tab().url.clone();
                                            println!("Reload button clicked: {}", current_url);
                                            navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &current_url, false, &services);
                                            }
                                        }
                                        ui::ChromeClick::Omnibox | ui::ChromeClick::SecurityChip => {
                                            if !address_bar.is_focused {
                                                let url = tab_manager.active_tab().url.clone();
                                                focus_omnibox(&mut address_bar, &url);
                                            } else if hit == ui::ChromeClick::Omnibox {
                                                let pos = ui::omnibox_char_at(&layout, &address_bar.url_text, address_bar.cursor, mx);
                                                address_bar.set_cursor(pos, modifiers_state.shift_key());
                                                omnibox_drag = true;
                                            }
                                            state.window.request_redraw();
                                        }
                                        ui::ChromeClick::Suggestion(i) => {
                                            if let Some(sg) = chrome.suggestions.get(i) {
                                                let target = sg.target.clone();
                                                navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &target, true, &services);
                                            }
                                        }
                                        ui::ChromeClick::BookmarkToggle => {
                                            let active = tab_manager.active_tab();
                                            let added = bookmark_manager.toggle_bookmark(&active.title, &active.url);
                                            println!("Bookmark toggled: {} -> {}", active.url, if added { "Bookmarked" } else { "Removed" });
                                            let _ = bookmark_manager.save_to_disk(&ui::BookmarkManager::default_storage_path());
                                            state.window.request_redraw();
                                        }
                                        ui::ChromeClick::ShieldToggle => {
                                            privacy_dashboard.toggle();
                                            println!("Privacy Shield dashboard toggled: is_open={}", privacy_dashboard.is_open);
                                            state.window.request_redraw();
                                        }
                                        ui::ChromeClick::DevToolsToggle => {
                                            devtools.toggle();
                                            println!("DevTools toggled: is_open={}", devtools.is_open);
                                            state.window.request_redraw();
                                        }
                                        ui::ChromeClick::BookmarkUrl(target_url) => {
                                            println!("Bookmark clicked: {}", target_url);
                                            navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &target_url, true, &services);
                                        }
                                        ui::ChromeClick::MenuButton => {
                                            chrome.menu_open = !chrome.menu_open;
                                            state.window.request_redraw();
                                        }
                                        ui::ChromeClick::MenuItem(action) => {
                                            chrome.menu_open = false;
                                            match action {
                                                ui::MenuAction::NewTab => {
                                                    tab_manager.new_tab("New Tab", "kestrel://newtab");
                                                    sync_tab_ui(&tab_manager, &mut address_bar, &state.window);
                                                    focus_omnibox(&mut address_bar, "kestrel://newtab");
                                                }
                                                ui::MenuAction::Bookmarks => {
                                                    navigate_tab(&mut tab_manager, &mut address_bar, &state.window, "kestrel://bookmarks", true, &services);
                                                }
                                                ui::MenuAction::History => {
                                                    navigate_tab(&mut tab_manager, &mut address_bar, &state.window, "kestrel://history", true, &services);
                                                }
                                                ui::MenuAction::Settings => {
                                                    navigate_tab(&mut tab_manager, &mut address_bar, &state.window, "kestrel://settings", true, &services);
                                                }
                                                ui::MenuAction::About => {
                                                    navigate_tab(&mut tab_manager, &mut address_bar, &state.window, "kestrel://about", true, &services);
                                                }
                                                ui::MenuAction::Privacy => {
                                                    privacy_dashboard.toggle();
                                                }
                                                ui::MenuAction::DevTools => {
                                                    devtools.toggle();
                                                }
                                                ui::MenuAction::ToggleBookmarksBar => {
                                                    chrome.show_bookmarks_bar = !chrome.show_bookmarks_bar;
                                                }
                                            }
                                            state.window.request_redraw();
                                        }
                                        ui::ChromeClick::Overlay => {}
                                        ui::ChromeClick::None => {
                                            if my > layout.total_h {
                                                let content_y = (my - layout.total_h) + tab_manager.active_tab().scroll_y;
                                                if let Some(ref ltree) = current_layout_root {
                                                    if let Some(href) = ltree.hit_test_link(mx, content_y) {
                                                        if href == "kestrel://search" {
                                                            // The New Tab search box simply focuses the omnibox.
                                                            focus_omnibox(&mut address_bar, "kestrel://newtab");
                                                            state.window.request_redraw();
                                                        } else {
                                                            let current_base = tab_manager.active_tab().url.clone();
                                                            let target_url = net::resolve_url(&current_base, href);
                                                            println!("Hyperlink clicked: '{}' -> '{}'", href, target_url);
                                                            navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &target_url, true, &services);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    WindowEvent::KeyboardInput { event: key_event, .. } => {
                        if key_event.state == winit::event::ElementState::Pressed {
                            let ctrl = modifiers_state.control_key();
                            let alt = modifiers_state.alt_key();
                            match &key_event.logical_key {
                                Key::Named(NamedKey::ArrowDown) => {
                                    if address_bar.is_focused && !chrome.suggestions.is_empty() {
                                        chrome.suggestion_index = (chrome.suggestion_index + 1) % chrome.suggestions.len();
                                    } else {
                                        tab_manager.active_tab_mut().scroll_y += 25.0;
                                    }
                                    state.window.request_redraw();
                                }
                                Key::Named(NamedKey::ArrowUp) => {
                                    if address_bar.is_focused && !chrome.suggestions.is_empty() {
                                        let n = chrome.suggestions.len();
                                        chrome.suggestion_index = (chrome.suggestion_index + n - 1) % n;
                                    } else {
                                        let active = tab_manager.active_tab_mut();
                                        active.scroll_y = (active.scroll_y - 25.0).max(0.0);
                                    }
                                    state.window.request_redraw();
                                }
                                Key::Named(NamedKey::Backspace) => {
                                    if address_bar.is_focused {
                                        if ctrl { address_bar.delete_word(false); } else { address_bar.backspace(); }
                                        chrome.suggestion_index = 0;
                                        state.window.request_redraw();
                                    }
                                }
                                Key::Named(NamedKey::Delete) if address_bar.is_focused => {
                                    if ctrl { address_bar.delete_word(true); } else { address_bar.delete(); }
                                    chrome.suggestion_index = 0;
                                    state.window.request_redraw();
                                }
                                Key::Named(NamedKey::ArrowLeft) if address_bar.is_focused && !alt => {
                                    address_bar.move_left(modifiers_state.shift_key(), ctrl);
                                    state.window.request_redraw();
                                }
                                Key::Named(NamedKey::ArrowRight) if address_bar.is_focused && !alt => {
                                    address_bar.move_right(modifiers_state.shift_key(), ctrl);
                                    state.window.request_redraw();
                                }
                                Key::Named(NamedKey::Home) if address_bar.is_focused => {
                                    address_bar.home(modifiers_state.shift_key());
                                    state.window.request_redraw();
                                }
                                Key::Named(NamedKey::End) if address_bar.is_focused => {
                                    address_bar.end(modifiers_state.shift_key());
                                    state.window.request_redraw();
                                }
                                Key::Named(NamedKey::ArrowLeft) if alt => {
                                    if let Some(prev_url) = tab_manager.active_tab_mut().history.go_back() {
                                        println!("Going back to: {}", prev_url);
                                        navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &prev_url, false, &services);
                                    }
                                }
                                Key::Named(NamedKey::ArrowRight) if alt => {
                                    if let Some(next_url) = tab_manager.active_tab_mut().history.go_forward() {
                                        println!("Going forward to: {}", next_url);
                                        navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &next_url, false, &services);
                                    }
                                }
                                Key::Named(NamedKey::F5) => {
                                    let current_url = tab_manager.active_tab().url.clone();
                                    println!("Reloading (F5): {}", current_url);
                                    navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &current_url, false, &services);
                                }
                                Key::Named(NamedKey::Enter) => {
                                    if address_bar.is_focused && !address_bar.url_text.trim().is_empty() {
                                        let target_url = match chrome.suggestions.get(chrome.suggestion_index) {
                                            Some(sg) => net::format_url_or_search_query(&sg.target),
                                            None => address_bar.resolve_query(),
                                        };
                                        println!("Fetching: {}", target_url);
                                        navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &target_url, true, &services);
                                    }
                                }
                                Key::Named(NamedKey::Escape) => {
                                    if chrome.menu_open {
                                        chrome.menu_open = false;
                                    } else if context_menu.is_visible {
                                        context_menu.hide();
                                    } else if address_bar.is_focused {
                                        let url = tab_manager.active_tab().url.clone();
                                        address_bar.set_text(&url);
                                    } else {
                                        stop_loading(&mut tab_manager, &mut address_bar);
                                    }
                                    state.window.request_redraw();
                                }
                                Key::Named(NamedKey::F12) => {
                                    devtools.toggle();
                                    println!("\n=== DEVTOOLS (F12) ===");
                                    println!("Status: is_open={}", devtools.is_open);
                                    println!("Active URL: {}", tab_manager.active_tab().url);
                                    println!("Active Title: {}", tab_manager.active_tab().title);
                                    state.window.request_redraw();
                                }
                                Key::Named(NamedKey::Tab) if ctrl => {
                                    if modifiers_state.shift_key() {
                                        tab_manager.cycle_backward();
                                        println!("Tab cycle backward (Ctrl+Shift+Tab) -> Tab #{}", tab_manager.active_index + 1);
                                    } else {
                                        tab_manager.cycle_forward();
                                        println!("Tab cycle forward (Ctrl+Tab) -> Tab #{}", tab_manager.active_index + 1);
                                    }
                                    sync_tab_ui(&tab_manager, &mut address_bar, &state.window);
                                }
                                Key::Named(NamedKey::Space) => {
                                    if address_bar.is_focused {
                                        address_bar.insert_char(' ');
                                        chrome.suggestion_index = 0;
                                    } else {
                                        // Page-down like every other browser.
                                        let layout = chrome_layout!();
                                        let viewport_h = (state.size.height as f32 - layout.total_h).max(100.0);
                                        let max_scroll = (document_height - viewport_h).max(0.0);
                                        let step = viewport_h * 0.85 * if modifiers_state.shift_key() { -1.0 } else { 1.0 };
                                        let tab = tab_manager.active_tab_mut();
                                        tab.target_scroll_y = (tab.target_scroll_y + step).clamp(0.0, max_scroll);
                                    }
                                    state.window.request_redraw();
                                }
                                Key::Character(ch_str) if ctrl => {
                                    match ch_str.to_ascii_lowercase().as_str() {
                                        "a" if address_bar.is_focused => {
                                            address_bar.select_all();
                                            state.window.request_redraw();
                                        }
                                        "c" if address_bar.is_focused => {
                                            if let Some(t) = address_bar.selected_text() {
                                                clipboard::set_text(&t);
                                            }
                                        }
                                        "x" if address_bar.is_focused => {
                                            if let Some(t) = address_bar.selected_text() {
                                                clipboard::set_text(&t);
                                                address_bar.delete_selection();
                                                chrome.suggestion_index = 0;
                                                state.window.request_redraw();
                                            }
                                        }
                                        "v" => {
                                            if let Some(t) = clipboard::get_text() {
                                                if !address_bar.is_focused {
                                                    let url = tab_manager.active_tab().url.clone();
                                                    focus_omnibox(&mut address_bar, &url);
                                                    address_bar.select_all();
                                                }
                                                address_bar.insert_str(&t);
                                                chrome.suggestion_index = 0;
                                                state.window.request_redraw();
                                            }
                                        }
                                        "r" => {
                                            let current_url = tab_manager.active_tab().url.clone();
                                            println!("Reloading (Ctrl+R): {}", current_url);
                                            navigate_tab(&mut tab_manager, &mut address_bar, &state.window, &current_url, false, &services);
                                        }
                                        "t" => {
                                            println!("Opening new tab (Ctrl+T)");
                                            tab_manager.new_tab("New Tab", "kestrel://newtab");
                                            sync_tab_ui(&tab_manager, &mut address_bar, &state.window);
                                            focus_omnibox(&mut address_bar, "kestrel://newtab");
                                        }
                                        "w" => {
                                            println!("Closing tab (Ctrl+W): #{}", tab_manager.active_index + 1);
                                            tab_manager.close_tab(tab_manager.active_index);
                                            sync_tab_ui(&tab_manager, &mut address_bar, &state.window);
                                        }
                                        "l" => {
                                            let url = tab_manager.active_tab().url.clone();
                                            focus_omnibox(&mut address_bar, &url);
                                            state.window.request_redraw();
                                        }
                                        "b" if modifiers_state.shift_key() => {
                                            chrome.show_bookmarks_bar = !chrome.show_bookmarks_bar;
                                            state.window.request_redraw();
                                        }
                                        "p" => {
                                            privacy_dashboard.toggle();
                                            println!("Privacy Shield dashboard toggled (Ctrl+P): is_open={}", privacy_dashboard.is_open);
                                            state.window.request_redraw();
                                        }
                                        "d" => {
                                            let active = tab_manager.active_tab();
                                            let added = bookmark_manager.toggle_bookmark(&active.title, &active.url);
                                            println!("Bookmark toggled (Ctrl+D): {} -> {}", active.url, if added { "Bookmarked" } else { "Removed" });
                                            let _ = bookmark_manager.save_to_disk(&ui::BookmarkManager::default_storage_path());
                                            state.window.request_redraw();
                                        }
                                        "+" | "=" => {
                                            tab_manager.active_tab_mut().zoom_in();
                                            println!("Zoom level: {:.0}%", tab_manager.active_tab().zoom_level * 100.0);
                                            state.window.request_redraw();
                                        }
                                        "-" => {
                                            tab_manager.active_tab_mut().zoom_out();
                                            println!("Zoom level: {:.0}%", tab_manager.active_tab().zoom_level * 100.0);
                                            state.window.request_redraw();
                                        }
                                        "0" => {
                                            tab_manager.active_tab_mut().reset_zoom();
                                            state.window.request_redraw();
                                        }
                                        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                                            if let Ok(num) = ch_str.parse::<usize>() {
                                                if tab_manager.select_tab_by_number(num) {
                                                    println!("Jumped to tab #{} (Ctrl+{})", num, num);
                                                    sync_tab_ui(&tab_manager, &mut address_bar, &state.window);
                                                }
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                Key::Character(ch_str) if !alt => {
                                    // Typing anywhere starts a new omnibox entry, like a real browser.
                                    if !address_bar.is_focused {
                                        let url = tab_manager.active_tab().url.clone();
                                        focus_omnibox(&mut address_bar, &url);
                                        address_bar.select_all();
                                    }
                                    for c in ch_str.chars() {
                                        address_bar.insert_char(c);
                                    }
                                    chrome.suggestion_index = 0;
                                    state.window.request_redraw();
                                }
                                _ => {}
                            }
                        }
                    }
                    WindowEvent::RedrawRequested => {
                        apply_finished_loads(&mut tab_manager, &mut address_bar, &state.window, &services);
                        chrome.time = start_time.elapsed().as_secs_f32();
                        if tab_manager.tabs.iter().any(|t| t.loading.is_some()) {
                            // Keep the spinner / progress bar animating.
                            state.window.request_redraw();
                        }
                        let layout = chrome_layout!();
                        state.content_top = layout.total_h;
                        let ui_scale = layout.scale;
                        let active_tab = tab_manager.active_tab();
                        let is_bookmarked = bookmark_manager.is_bookmarked(&active_tab.url);
                        let blocked_trackers = tracker_blocker.total_blocked();
                        let temp_content_dom = build_dom(Tokenizer::new(&active_tab.page_body).tokenize());
                        let devtools_html = devtools.render_html(&temp_content_dom, &active_tab.url);
                        let privacy_html = privacy_dashboard.render_html(&tracker_blocker, &active_tab.url);

                        let html_doc = format!(
                            r#"
                            <div class="page">
                                <div class="content">
                                    {}
                                </div>
                                {}
                                {}
                            </div>
                            "#,
                            active_tab.page_body,
                            privacy_html,
                            devtools_html
                        );

                        let css_doc = r#"
                            .page { width: 100%; margin: 0; padding: 0; background-color: #101319; }
                            .tab-strip { background-color: #080b11; padding: 6px 12px 0 12px; border-bottom: 1px solid #1e2433; }
                            .navbar { background-color: #131824; padding: 8px 14px; border-bottom: 1px solid #1e2433; margin: 0; }
                            .nav-controls { margin-bottom: 6px; }
                            .nav-btn { font-size: 12px; font-weight: bold; padding: 5px 12px; margin-right: 6px; border-radius: 6px; border: 1px solid #2d3748; }
                            .nav-title { color: #818cf8; font-weight: bold; margin: 0; font-size: 13px; }
                            .address-input { background-color: #080c14; color: #38bdf8; font-size: 13px; font-weight: 500; padding: 7px 16px; margin: 4px 0 0 0; border-radius: 20px; border: 1px solid #2d3748; }
                            .bookmarks-bar { background-color: #0d121c; padding: 6px 16px; border-bottom: 1px solid #1a2230; font-size: 12px; }
                            .content { width: 100%; min-height: 500px; background-color: #101319; }
                            .card { padding: 20px; background-color: #111827; border-radius: 12px; border: 1px solid #1f2937; margin: 16px; }
                            p { color: #cbd5e1; font-size: 15px; margin: 6px 0; }
                            h2 { color: #f8fafc; margin: 4px 0; }
                            .devtools-panel { background-color: #020617; border-width: 2px; border-color: #38bdf8; padding: 10px; margin-top: 14px; }
                            .devtools-title { color: #38bdf8; font-weight: bold; font-size: 13px; margin: 0 0 6px 0; }
                            .devtools-tabs { margin-bottom: 8px; }
                            .devtools-tab { color: #94a3b8; font-size: 12px; margin-right: 8px; font-weight: bold; }
                            .devtools-tab-active { color: #38bdf8; font-weight: bold; }
                            .devtools-subhead { color: #f8fafc; font-size: 12px; font-weight: bold; margin: 4px 0; }
                            .devtools-code-box { background-color: #0f172a; padding: 8px; border-width: 1px; border-color: #1e293b; margin: 4px 0; }
                            .devtools-node { color: #e2e8f0; font-size: 11px; margin: 2px 0; }
                            .devtools-tag { color: #f43f5e; font-weight: bold; }
                            .devtools-attr { color: #facc15; }
                            .devtools-text-node { color: #4ade80; font-size: 11px; margin: 1px 0; }
                            .devtools-comment { color: #64748b; font-size: 11px; margin: 1px 0; }
                            .devtools-metric-label { color: #a855f7; font-size: 11px; margin-top: 6px; }
                            .devtools-console-box { background-color: #0f172a; padding: 8px; border-width: 1px; border-color: #1e293b; }
                            .devtools-console-entry { color: #38bdf8; font-size: 11px; margin: 2px 0; }
                            .devtools-network { margin-top: 4px; }
                            .devtools-net-box { background-color: #0f172a; padding: 8px; border-width: 1px; border-color: #1e293b; }
                            .devtools-net-entry { color: #22c55e; font-size: 11px; margin: 2px 0; }
                            .devtools-perf { margin-top: 4px; }
                            .devtools-perf-item { color: #cbd5e1; font-size: 12px; margin: 3px 0; }
                        "#;

                        let dom_tree = build_dom(Tokenizer::new(&html_doc).tokenize());
                        let mut stylesheet = css::default_user_agent_stylesheet();
                        let author_sheet = CssParser::new(CssTokenizer::new(css_doc).tokenize()).parse();
                        stylesheet.rules.extend(author_sheet.rules);

                        // Merge embedded <style> blocks from the loaded page into stylesheet cascade
                        for node in &dom_tree.nodes {
                            if let dom::NodeType::Element(elem) = &node.node_type {
                                if elem.tag.to_ascii_lowercase() == "style" {
                                    for child_idx in &node.children {
                                        if let dom::NodeType::Text(css_text) = &dom_tree.nodes[*child_idx].node_type {
                                            let parsed_sheet = CssParser::new(CssTokenizer::new(css_text).tokenize()).parse();
                                            stylesheet.rules.extend(parsed_sheet.rules);
                                        }
                                    }
                                }
                            }
                        }

                        let styles = compute_styles(&dom_tree, &stylesheet);

                        if let Some(mut layout_root) = build_layout_tree(&dom_tree, &styles, dom_tree.root) {
                            let viewport_width = state.size.width as f32;
                            layout_tree(&mut layout_root, viewport_width, &styles);

                            // Update document height, clamp scroll, and advance the
                            // smooth-scroll animation.
                            document_height = layout_root.total_document_height();
                            let viewport_h = (state.size.height as f32 - layout.total_h).max(100.0);
                            let max_scroll = (document_height - viewport_h).max(0.0);
                            {
                                let tab = tab_manager.active_tab_mut();
                                tab.clamp_scroll(max_scroll);
                                if tab.tick_scroll() {
                                    state.window.request_redraw();
                                }
                            }
                            let mut paint_commands = paint::build_display_list(&layout_root, &styles);

                            // Native Browser Chrome (Fixed atop the viewport)
                            let chrome_commands = ui::build_chrome_display_list(
                                &layout,
                                &tab_manager,
                                &chrome,
                                &address_bar.url_text,
                                is_bookmarked,
                                blocked_trackers,
                                &bookmark_manager,
                            );
                            paint_commands.extend(chrome_commands);
                            paint_commands.extend(ui::build_context_menu_display_list(
                                &context_menu,
                                ui_scale,
                                mouse_pos,
                            ));

                            // Rasterize inline <svg> nodes or queue remote image fetches
                            for cmd in &paint_commands {
                                if let paint::PaintCommand::DrawImage { src, .. } = cmd {
                                    if !image_pipeline.is_cached(src) {
                                        if let Some(id_str) = src.strip_prefix("svg://") {
                                            if let Ok(svg_id) = id_str.parse::<usize>() {
                                                if let Some(decoded) = render::svg::rasterize_dom_svg(
                                                    &dom_tree,
                                                    svg_id,
                                                ) {
                                                    if let Ok(mut cache) = image_pipeline.cache.lock() {
                                                        cache.insert(src, decoded);
                                                    }
                                                }
                                            }
                                        } else {
                                            let win = state.window.clone();
                                            image_pipeline.queue_fetch(src, move || {
                                                win.request_redraw();
                                            });
                                        }
                                    }
                                }
                            }

                            current_layout_root = Some(layout_root);
                            let scroll_y = tab_manager.active_tab().scroll_y;
                            let img_cache = image_pipeline.cache.lock().unwrap();
                            if let Err(e) = state.render_with_cache(&paint_commands, scroll_y, Some(&img_cache)) {
                                eprintln!("Render error: {:?}", e);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }).unwrap();
}

fn print_layout_box(lb: &layout::LayoutBox, depth: usize) {
    let indent = "  ".repeat(depth);
    let d = lb.dimensions.content;
    match lb.box_type {
        layout::BoxType::Block(node_idx) => {
            println!(
                "{indent}Block(node {node_idx}) x={:.0} y={:.0} w={:.0} h={:.0}",
                d.x, d.y, d.width, d.height
            );
        }
        layout::BoxType::Anonymous => {
            println!(
                "{indent}Text(\"{}\") x={:.0} y={:.0} w={:.0} h={:.0}",
                lb.text_content.as_deref().unwrap_or(""),
                d.x,
                d.y,
                d.width,
                d.height
            );
        }
    }
    for child in &lb.children {
        print_layout_box(child, depth + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::html::{Token, Tokenizer};

    #[test]
    fn tokenizes_simple_tag_with_text() {
        let tokens = Tokenizer::new("<p>hello</p>").tokenize();
        assert_eq!(
            tokens,
            vec![
                Token::StartTag {
                    name: "p".into(),
                    attributes: vec![],
                    self_closing: false
                },
                Token::Text("hello".into()),
                Token::EndTag { name: "p".into() },
                Token::Eof,
            ]
        );
    }

    #[test]
    fn tokenizes_attributes_quoted_and_unquoted() {
        let tokens = Tokenizer::new(r#"<a href="x.html" target=_blank>go</a>"#).tokenize();
        match &tokens[0] {
            Token::StartTag {
                name, attributes, ..
            } => {
                assert_eq!(name, "a");
                assert_eq!(
                    attributes,
                    &vec![
                        ("href".to_string(), "x.html".to_string()),
                        ("target".to_string(), "_blank".to_string()),
                    ]
                );
            }
            other => panic!("expected StartTag, got {:?}", other),
        }
    }

    #[test]
    fn tokenizes_self_closing_tag() {
        let tokens = Tokenizer::new("<br/>").tokenize();
        assert_eq!(
            tokens[0],
            Token::StartTag {
                name: "br".into(),
                attributes: vec![],
                self_closing: true
            }
        );
    }

    #[test]
    fn tokenizes_comment() {
        let tokens = Tokenizer::new("<!-- hi -->").tokenize();
        assert_eq!(tokens[0], Token::Comment(" hi ".into()));
    }

    #[test]
    fn tokenizes_doctype() {
        let tokens = Tokenizer::new("<!DOCTYPE html>").tokenize();
        assert_eq!(
            tokens[0],
            Token::Doctype {
                name: Some("html".into())
            }
        );
    }

    #[test]
    fn preserves_bengali_text() {
        let tokens = Tokenizer::new("<p>School</p>").tokenize();
        assert_eq!(tokens[1], Token::Text("School".into()));
    }

    #[test]
    fn never_panics_on_malformed_input() {
        // this must not panic -- that's the whole point of the security requirement
        let inputs = [
            "<div",
            "< >",
            "</>",
            "<a href=",
            "<a href=\"unterminated",
            "<!--unterminated comment",
            "<!weird",
        ];
        for input in inputs {
            let _ = Tokenizer::new(input).tokenize();
        }
    }
}

#[cfg(test)]
mod css_tests {
    use super::css::{CssParser, CssTokenizer};

    fn parse(src: &str) -> super::css::Stylesheet {
        let tokens = CssTokenizer::new(src).tokenize();
        CssParser::new(tokens).parse()
    }

    #[test]
    fn parses_simple_rule() {
        let sheet = parse("p { color: red; }");
        assert_eq!(sheet.rules.len(), 1);
        let rule = &sheet.rules[0];
        assert_eq!(rule.selectors[0].steps[0].1.tag.as_deref(), Some("p"));
        assert_eq!(rule.declarations[0].property, "color");
        assert_eq!(rule.declarations[0].value, "red");
    }

    #[test]
    fn parses_class_and_id_selectors() {
        let sheet = parse("div.card#main { width: 100%; }");
        let simple = &sheet.rules[0].selectors[0].steps[0].1;
        assert_eq!(simple.tag.as_deref(), Some("div"));
        assert_eq!(simple.classes, vec!["card".to_string()]);
        assert_eq!(simple.id.as_deref(), Some("main"));
    }

    #[test]
    fn parses_descendant_and_child_combinators() {
        let sheet = parse("div p { color: blue; } div > span { color: green; }");
        let descendant_selector = &sheet.rules[0].selectors[0];
        assert_eq!(descendant_selector.steps.len(), 2);
        assert_eq!(
            descendant_selector.steps[1].0,
            Some(super::css::Combinator::Descendant)
        );

        let child_selector = &sheet.rules[1].selectors[0];
        assert_eq!(
            child_selector.steps[1].0,
            Some(super::css::Combinator::Child)
        );
    }

    #[test]
    fn parses_multiple_selectors_in_list() {
        let sheet = parse("h1, h2, .title { margin: 0; }");
        assert_eq!(sheet.rules[0].selectors.len(), 3);
    }

    #[test]
    fn detects_important() {
        let sheet = parse("p { color: red !important; }");
        assert!(sheet.rules[0].declarations[0].important);
    }

    #[test]
    fn computes_specificity() {
        // #id (1,0,0) beats .class (0,1,0) beats type (0,0,1)
        let sheet = parse("#a { } .b { } div { }");
        assert_eq!(sheet.rules[0].selectors[0].specificity(), (1, 0, 0));
        assert_eq!(sheet.rules[1].selectors[0].specificity(), (0, 1, 0));
        assert_eq!(sheet.rules[2].selectors[0].specificity(), (0, 0, 1));
    }

    #[test]
    fn skips_at_rules_without_crashing() {
        let sheet =
            parse("@font-face { font-family: 'Test'; src: url('test.woff'); } p { color: red; }");
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(sheet.rules[0].declarations[0].property, "color");
    }

    #[test]
    fn parses_pseudo_classes() {
        let sheet = parse("#header, .nav a:hover { color: blue; } p:first-child { margin: 0; }");
        assert_eq!(sheet.rules.len(), 2);
        assert_eq!(sheet.rules[0].declarations[0].property, "color");
        let hover_sel = &sheet.rules[0].selectors[1];
        assert_eq!(hover_sel.steps[1].1.tag.as_deref(), Some("a"));
        assert_eq!(
            hover_sel.steps[1].1.pseudo_classes,
            vec![super::css::PseudoClass::Hover]
        );
        // Specificity of `.nav a:hover`: 1 class (.nav) + 1 pseudo-class (:hover) + 1 tag (a) = (0, 2, 1)
        assert_eq!(hover_sel.specificity(), (0, 2, 1));
    }

    #[test]
    fn malformed_selector_drops_whole_rule_cleanly() {
        let sheet = parse("div > > p { color: blue; } p { margin: 0; }");
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(sheet.rules[0].declarations[0].property, "margin");
    }

    #[test]
    fn never_panics_on_malformed_css() {
        let inputs = [
            "div { color",
            "div { : red; }",
            "div { color: ; }",
            "} } } div { color: red; }",
            ". { color: red; }",
            "div >",
            "@weird",
        ];
        for input in inputs {
            let _ = parse(input);
        }
    }
}

#[cfg(test)]
mod batch3_tests {
    use super::css::{CssParser, CssTokenizer};
    use super::dom::build_dom;
    use super::html::Tokenizer;
    use super::layout::{build_layout_tree, layout_tree, BoxType};
    use super::style::compute_styles;

    fn build(html: &str, css: &str) -> (super::dom::Dom, super::css::Stylesheet) {
        let dom = build_dom(Tokenizer::new(html).tokenize());
        let sheet = CssParser::new(CssTokenizer::new(css).tokenize()).parse();
        (dom, sheet)
    }

    #[test]
    fn dom_builder_creates_correct_tree_shape() {
        let dom = build_dom(Tokenizer::new("<div><p>hi</p><p>bye</p></div>").tokenize());
        let div_idx = dom.nodes[dom.root].children[0];
        let div = dom.element_at(div_idx).unwrap();
        assert_eq!(div.tag, "div");
        assert_eq!(dom.nodes[div_idx].children.len(), 2);
    }

    #[test]
    fn dom_builder_recovers_from_mismatched_tags() {
        // </span> with no matching open <span> must not panic or corrupt the tree
        let dom = build_dom(Tokenizer::new("<div>text</span><p>ok</p></div>").tokenize());
        let div_idx = dom.nodes[dom.root].children[0];
        // both the stray text and the <p> should still be children of <div>
        assert_eq!(dom.nodes[div_idx].children.len(), 2);
    }

    #[test]
    fn dom_builder_handles_void_elements_without_consuming_stack() {
        let dom = build_dom(Tokenizer::new("<div><br><p>after br</p></div>").tokenize());
        let div_idx = dom.nodes[dom.root].children[0];
        // <br> should not have swallowed <p> as its child
        assert_eq!(dom.nodes[div_idx].children.len(), 2);
        let br_idx = dom.nodes[div_idx].children[0];
        assert_eq!(dom.nodes[br_idx].children.len(), 0);
    }

    #[test]
    fn style_matches_tag_class_and_id_selectors() {
        let (dom, sheet) = build(
            r#"<div id="main" class="card"><p>hi</p></div>"#,
            "#main { color: red; } .card { padding: 5px; } p { margin: 1px; }",
        );
        let styles = compute_styles(&dom, &sheet);
        let div_idx = dom.nodes[dom.root].children[0];
        let div_style = &styles[&div_idx];
        assert_eq!(div_style.get("color"), Some(&"red".to_string()));
        assert_eq!(div_style.get("padding"), Some(&"5px".to_string()));
    }

    #[test]
    fn style_cascade_respects_specificity_over_source_order() {
        // .a comes later in source but #id has higher specificity and must win
        let (dom, sheet) = build(
            r#"<div id="x" class="a"></div>"#,
            "#x { color: blue; } .a { color: red; }",
        );
        let styles = compute_styles(&dom, &sheet);
        let div_idx = dom.nodes[dom.root].children[0];
        assert_eq!(styles[&div_idx].get("color"), Some(&"blue".to_string()));
    }

    #[test]
    fn style_important_beats_higher_specificity() {
        let (dom, sheet) = build(
            r#"<div id="x" class="a"></div>"#,
            "#x { color: blue; } .a { color: red !important; }",
        );
        let styles = compute_styles(&dom, &sheet);
        let div_idx = dom.nodes[dom.root].children[0];
        assert_eq!(styles[&div_idx].get("color"), Some(&"red".to_string()));
    }

    #[test]
    fn style_inherits_color_from_parent() {
        let (dom, sheet) = build(r#"<div><p>hi</p></div>"#, "div { color: green; }");
        let styles = compute_styles(&dom, &sheet);
        let div_idx = dom.nodes[dom.root].children[0];
        let p_idx = dom.nodes[div_idx].children[0];
        assert_eq!(styles[&p_idx].get("color"), Some(&"green".to_string()));
    }

    #[test]
    fn style_child_combinator_matches_direct_child_only() {
        let (dom, sheet) = build(
            r#"<div><span><em>deep</em></span><em>direct</em></div>"#,
            "div > em { color: red; }",
        );
        let styles = compute_styles(&dom, &sheet);
        let div_idx = dom.nodes[dom.root].children[0];
        let span_idx = dom.nodes[div_idx].children[0];
        let deep_em_idx = dom.nodes[span_idx].children[0];
        let direct_em_idx = dom.nodes[div_idx].children[1];
        assert!(styles
            .get(&deep_em_idx)
            .and_then(|s| s.get("color"))
            .is_none());
        assert_eq!(
            styles.get(&direct_em_idx).and_then(|s| s.get("color")),
            Some(&"red".to_string())
        );
    }

    #[test]
    fn layout_block_boxes_stack_vertically_and_fill_width() {
        let (dom, sheet) = build(
            r#"<div class="page"><p>one</p><p>two</p></div>"#,
            ".page { width: 300px; } p { height: 20px; margin: 5px 0; }",
        );
        let styles = compute_styles(&dom, &sheet);
        let mut root = build_layout_tree(&dom, &styles, dom.root).unwrap();
        layout_tree(&mut root, 800.0, &styles);

        let page_box = &root.children[0];
        assert_eq!(page_box.dimensions.content.width, 300.0);

        let p1 = &page_box.children[0];
        let p2 = &page_box.children[1];
        // p2 must start below p1's margin box (5px margin + 20px height + 5px margin)
        assert!(p2.dimensions.content.y > p1.dimensions.content.y);
        assert_eq!(p1.dimensions.content.height, 20.0);
    }

    #[test]
    fn layout_display_none_excludes_node_and_children() {
        let (dom, sheet) = build(
            r#"<div><p class="hidden">gone</p><p>visible</p></div>"#,
            ".hidden { display: none; }",
        );
        let styles = compute_styles(&dom, &sheet);
        let root = build_layout_tree(&dom, &styles, dom.root).unwrap();
        let div_box = &root.children[0];
        // only the visible <p> should have produced a layout box
        assert_eq!(div_box.children.len(), 1);
        assert!(matches!(div_box.children[0].box_type, BoxType::Block(_)));
    }

    #[test]
    fn never_panics_on_malformed_html_css_combo() {
        let combos = [
            ("<div", "div { color: red"),
            ("<div><p></div>", ". { }"),
            ("<div class=x>text<span>", "div > { color: red; }"),
        ];
        for (html, css) in combos {
            let (dom, sheet) = build(html, css);
            let styles = compute_styles(&dom, &sheet);
            if let Some(mut root) = build_layout_tree(&dom, &styles, dom.root) {
                layout_tree(&mut root, 800.0, &styles);
            }
        }
    }

    #[test]
    fn test_attribute_selector_matching() {
        let (dom, sheet) = build(
            r#"<div><input type="text" disabled><a href="https://example.org/test" target="_blank">link</a></div>"#,
            r#"input[type="text"][disabled] { background-color: #eee; } a[href*="example"][target] { color: #2563eb; }"#,
        );
        let styles = compute_styles(&dom, &sheet);
        let div_idx = dom.nodes[dom.root].children[0];
        let input_idx = dom.nodes[div_idx].children[0];
        let a_idx = dom.nodes[div_idx].children[1];

        assert_eq!(
            styles
                .get(&input_idx)
                .and_then(|s| s.get("background-color")),
            Some(&"#eee".to_string())
        );
        assert_eq!(
            styles.get(&a_idx).and_then(|s| s.get("color")),
            Some(&"#2563eb".to_string())
        );
    }

    #[test]
    fn test_css_variables_resolution_and_inheritance() {
        let (dom, sheet) = build(
            r#"<div class="box"><p class="text">content</p></div>"#,
            r#".box { --accent: #38bdf8; } .text { color: var(--accent); }"#,
        );
        let styles = compute_styles(&dom, &sheet);
        let div_idx = dom.nodes[dom.root].children[0];
        let p_idx = dom.nodes[div_idx].children[0];

        assert_eq!(
            styles.get(&div_idx).and_then(|s| s.get("--accent")),
            Some(&"#38bdf8".to_string())
        );
        assert_eq!(
            styles.get(&p_idx).and_then(|s| s.get("color")),
            Some(&"#38bdf8".to_string())
        );
    }

    #[test]
    fn test_css_variables_fallback() {
        let (dom, sheet) = build(
            r#"<div><p>content</p></div>"#,
            r#"p { color: var(--undefined-color, #10b981); }"#,
        );
        let styles = compute_styles(&dom, &sheet);
        let div_idx = dom.nodes[dom.root].children[0];
        let p_idx = dom.nodes[div_idx].children[0];

        assert_eq!(
            styles.get(&p_idx).and_then(|s| s.get("color")),
            Some(&"#10b981".to_string())
        );
    }

    #[test]
    fn test_user_agent_stylesheet_defaults_and_override() {
        use super::style::compute_styles_with_ua;
        let (dom, sheet) = build(
            r#"<div><h1>Heading</h1><p>Paragraph</p></div>"#,
            r#"h1 { color: #dc2626; }"#,
        );
        let styles = compute_styles_with_ua(&dom, &sheet);
        let div_idx = dom.nodes[dom.root].children[0];
        let h1_idx = dom.nodes[div_idx].children[0];
        let p_idx = dom.nodes[div_idx].children[1];

        // h1 has custom color from author sheet
        assert_eq!(
            styles.get(&h1_idx).and_then(|s| s.get("color")),
            Some(&"#dc2626".to_string())
        );
        // h1 retains user-agent font-weight: bold and font-size: 28px
        assert_eq!(
            styles.get(&h1_idx).and_then(|s| s.get("font-weight")),
            Some(&"bold".to_string())
        );
        assert_eq!(
            styles.get(&h1_idx).and_then(|s| s.get("font-size")),
            Some(&"28px".to_string())
        );
        // p gets user agent default block display
        assert_eq!(
            styles.get(&p_idx).and_then(|s| s.get("display")),
            Some(&"block".to_string())
        );
    }

    #[test]
    fn test_media_queries_viewport_and_color_scheme() {
        use super::style::compute_styles_with_viewport;
        let (dom, sheet) = build(
            r#"<div><p>Responsive text</p></div>"#,
            r#"p { color: #111827; } @media (max-width: 600px) { p { color: #3b82f6; } } @media (prefers-color-scheme: dark) { p { background: #000000; } }"#,
        );
        let div_idx = dom.nodes[dom.root].children[0];
        let p_idx = dom.nodes[div_idx].children[0];

        // Desktop viewport (1024px, light)
        let desktop_styles = compute_styles_with_viewport(&dom, &sheet, 1024.0, false);
        assert_eq!(
            desktop_styles.get(&p_idx).and_then(|s| s.get("color")),
            Some(&"#111827".to_string())
        );
        assert_eq!(
            desktop_styles.get(&p_idx).and_then(|s| s.get("background")),
            None
        );

        // Mobile viewport (500px, light) -> triggers max-width: 600px
        let mobile_styles = compute_styles_with_viewport(&dom, &sheet, 500.0, false);
        assert_eq!(
            mobile_styles.get(&p_idx).and_then(|s| s.get("color")),
            Some(&"#3b82f6".to_string())
        );
        assert_eq!(
            mobile_styles.get(&p_idx).and_then(|s| s.get("background")),
            None
        );

        // Mobile dark mode (500px, dark) -> triggers both max-width and prefers-color-scheme: dark
        let dark_styles = compute_styles_with_viewport(&dom, &sheet, 500.0, true);
        assert_eq!(
            dark_styles.get(&p_idx).and_then(|s| s.get("color")),
            Some(&"#3b82f6".to_string())
        );
        assert_eq!(
            dark_styles.get(&p_idx).and_then(|s| s.get("background")),
            Some(&"#000000".to_string())
        );
    }

    #[test]
    fn test_css_grid_track_sizing_and_placement() {
        let (dom, sheet) = build(
            r#"<div class="grid"><div class="item">1</div><div class="item">2</div><div class="item">3</div><div class="item">4</div></div>"#,
            r#".grid { display: grid; width: 620px; grid-template-columns: repeat(3, 200px); gap: 10px; } .item { height: 50px; }"#,
        );
        let styles = compute_styles(&dom, &sheet);
        let mut root_box = build_layout_tree(&dom, &styles, dom.root).unwrap();
        layout_tree(&mut root_box, 800.0, &styles);

        let grid_box = &root_box.children[0];
        assert_eq!(grid_box.dimensions.content.width, 620.0);
        assert_eq!(grid_box.children.len(), 4);

        // Row 0: 3 items with 10px gap
        assert_eq!(grid_box.children[0].dimensions.content.x, 0.0);
        assert_eq!(grid_box.children[0].dimensions.content.y, 0.0);
        assert_eq!(grid_box.children[1].dimensions.content.x, 210.0);
        assert_eq!(grid_box.children[1].dimensions.content.y, 0.0);
        assert_eq!(grid_box.children[2].dimensions.content.x, 420.0);
        assert_eq!(grid_box.children[2].dimensions.content.y, 0.0);

        // Row 1: 4th item wrapped to next line
        assert_eq!(grid_box.children[3].dimensions.content.x, 0.0);
        assert_eq!(grid_box.children[3].dimensions.content.y, 60.0); // 50px height + 10px row-gap
    }

    #[test]
    fn test_flexbox_wrap_and_grow() {
        let (dom, sheet) = build(
            r#"<div class="flex-container"><div class="c1">A</div><div class="c2">B</div></div>"#,
            r#".flex-container { display: flex; width: 300px; } .c1 { width: 100px; flex-grow: 1; } .c2 { width: 100px; flex-grow: 1; }"#,
        );
        let styles = compute_styles(&dom, &sheet);
        let mut root_box = build_layout_tree(&dom, &styles, dom.root).unwrap();
        layout_tree(&mut root_box, 800.0, &styles);

        let flex_box = &root_box.children[0];
        // 300px container with two items (100px initial width each, free space 100px, 50px grow each)
        assert_eq!(flex_box.children[0].dimensions.content.width, 150.0);
        assert_eq!(flex_box.children[1].dimensions.content.width, 150.0);
        assert_eq!(flex_box.children[1].dimensions.content.x, 150.0);
    }
}
