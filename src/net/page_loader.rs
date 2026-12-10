//! Off-thread page loading.
//!
//! `start` returns immediately; a worker thread downloads the document and its
//! stylesheets, runs inline scripts, extracts the title and sends a
//! [`LoadedPage`] back. The UI thread picks results up with `drain` and applies
//! only those whose token still matches the tab's pending load, so pressing
//! Stop (or navigating elsewhere) simply makes the old result get ignored.
//!
//! Only plain `String`s cross the thread boundary: the DOM and JS runtime are
//! created and dropped inside the worker.

use std::cell::Cell;
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Debug, Clone)]
pub struct LoadedPage {
    pub tab_id: usize,
    pub token: u64,
    pub url: String,
    pub is_new: bool,
    pub title: String,
    pub body: String,
    /// Image URLs found in the page, to be handed to the image pipeline.
    pub images: Vec<String>,
    pub failed: bool,
}

pub struct PageLoader {
    tx: Sender<LoadedPage>,
    rx: Receiver<LoadedPage>,
    next_token: Cell<u64>,
}

impl Default for PageLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl PageLoader {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        PageLoader { tx, rx, next_token: Cell::new(1) }
    }

    /// Starts loading `url` for `tab_id`; `wake` is called from the worker when
    /// the result is ready (used to request a redraw). Returns the load token.
    pub fn start(
        &self,
        tab_id: usize,
        url: &str,
        is_new: bool,
        wake: impl Fn() + Send + 'static,
    ) -> u64 {
        let token = self.next_token.get();
        self.next_token.set(token + 1);
        let tx = self.tx.clone();
        let url = url.to_string();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(|| load_page(&url))
                .unwrap_or_else(|_| error_page(&url, "The page crashed the renderer while loading."));
            let _ = tx.send(LoadedPage {
                tab_id,
                token,
                url,
                is_new,
                title: result.title,
                body: result.body,
                images: result.images,
                failed: result.failed,
            });
            wake();
        });
        token
    }

    /// All results that arrived since the last call.
    pub fn drain(&self) -> Vec<LoadedPage> {
        self.rx.try_iter().collect()
    }
}

struct Loaded {
    title: String,
    body: String,
    images: Vec<String>,
    failed: bool,
}

pub fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Friendly, themed error page with a retry link.
pub fn error_page_html(url: &str, message: &str) -> String {
    format!(
        r#"<div style="background-color: #101319; min-height: 100vh; padding: 110px 24px; color: #e6eaf2;">
            <div style="max-width: 560px; margin: 0 auto;">
                <h1 style="color: #e6eaf2; font-size: 28px; margin: 0 0 10px 0;">This page can't be reached</h1>
                <p style="color: #98a2b3; font-size: 15px; margin: 0 0 6px 0;">{url}</p>
                <p style="color: #f87171; font-size: 14px; margin: 0 0 26px 0;">{msg}</p>
                <a href="{url}" style="color: #38bdf8; font-size: 15px; text-decoration: none;">Try again</a>
            </div>
        </div>"#,
        url = escape_html(url),
        msg = escape_html(message),
    )
}

fn error_page(url: &str, message: &str) -> Loaded {
    Loaded {
        title: "Can't reach this page".to_string(),
        body: error_page_html(url, message),
        images: Vec::new(),
        failed: true,
    }
}

fn load_page(url: &str) -> Loaded {
    match super::fetch(url) {
        Ok(resp) => {
            let raw_body = resp.body_as_string();
            let mut dom = crate::dom::build_dom(crate::html::Tokenizer::new(&raw_body).tokenize());
            let res = super::discover_resources(&dom, url);
            let external_css = super::ResourceLoader::fetch_all_stylesheets(&res.stylesheets);

            let scripts = crate::js::JsRuntime::extract_scripts(&dom);
            if !scripts.is_empty() {
                let mut runtime = crate::js::JsRuntime::new();
                for s in &scripts {
                    let _ = runtime.execute(s, &mut dom);
                }
            }

            let title = dom
                .get_elements_by_tag_name("title")
                .first()
                .map(|&idx| dom.text_content(idx).trim().to_string())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| url.to_string());
            let body = if external_css.is_empty() {
                raw_body
            } else {
                format!("<style>{}</style>{}", external_css, raw_body)
            };
            Loaded { title, body, images: res.images.clone(), failed: false }
        }
        Err(err) => error_page(url, &err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn error_page_escapes_markup() {
        let html = error_page_html("http://x/?<b>", "bad <script>");
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("Try again"));
    }

    #[test]
    fn tokens_increase_and_unreachable_host_returns_error_page_without_blocking() {
        let loader = PageLoader::new();
        let t0 = std::time::Instant::now();
        // Port 1 on localhost refuses immediately; no external network needed.
        let a = loader.start(7, "http://127.0.0.1:1/", true, || {});
        let b = loader.start(7, "http://127.0.0.1:1/x", false, || {});
        assert!(b > a);
        assert!(t0.elapsed() < Duration::from_millis(500), "start() must not block");

        let mut got = Vec::new();
        for _ in 0..100 {
            got.extend(loader.drain());
            if got.len() >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(got.len(), 2);
        assert!(got.iter().all(|p| p.failed && p.tab_id == 7));
        assert!(got.iter().any(|p| p.token == a && p.is_new));
    }
}
