#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionKind {
    Search,
    Site,
}

/// One row in the omnibox dropdown.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub kind: SuggestionKind,
    pub title: String,
    pub detail: String,
    /// What gets navigated to when the row is chosen.
    pub target: String,
}

#[derive(Debug, Clone)]
pub struct AddressBar {
    pub url_text: String,
    pub is_focused: bool,
    /// The whole text is selected: the next keystroke replaces it.
    pub select_all: bool,
}

impl AddressBar {
    pub fn new(initial_url: &str) -> Self {
        AddressBar {
            url_text: initial_url.to_string(),
            is_focused: false,
            select_all: false,
        }
    }

    /// Focus the omnibox with its whole text selected (click / Ctrl+L).
    pub fn focus_select_all(&mut self) {
        self.is_focused = true;
        self.select_all = true;
    }

    pub fn blur(&mut self) {
        self.is_focused = false;
        self.select_all = false;
    }

    pub fn insert_char(&mut self, c: char) {
        if !c.is_control() {
            if self.select_all {
                self.url_text.clear();
                self.select_all = false;
            }
            self.url_text.push(c);
        }
    }

    pub fn backspace(&mut self) {
        if self.select_all {
            self.url_text.clear();
            self.select_all = false;
        } else {
            self.url_text.pop();
        }
    }

    /// Replaces the text (navigation, tab switch). Drops focus/selection.
    pub fn set_text(&mut self, text: &str) {
        self.url_text = text.to_string();
        self.blur();
    }

    pub fn resolve_query(&self) -> String {
        crate::net::format_url_or_search_query(&self.url_text)
    }

    pub fn generate_suggestions(&self) -> Vec<String> {
        let input = self.url_text.trim().to_ascii_lowercase();
        if input.is_empty() {
            return Vec::new();
        }

        let popular_sites = [
            ("google", "https://google.com"),
            ("youtube", "https://youtube.com"),
            ("github", "https://github.com"),
            ("wikipedia", "https://wikipedia.org"),
            ("rust", "https://rust-lang.org"),
            ("reddit", "https://reddit.com"),
            ("twitter", "https://twitter.com"),
            ("chatgpt", "https://chatgpt.com"),
        ];

        let mut suggestions = Vec::new();

        for (keyword, url) in &popular_sites {
            if keyword.starts_with(&input) || input.contains(keyword) {
                suggestions.push(format!("Visit: {}", url));
            }
        }

        suggestions.push(format!("Google Search: \"{}\"", self.url_text));

        if !input.contains('.') && !input.contains('/') {
            suggestions.push(format!("https://www.{}.com", input));
        }

        suggestions.truncate(4);
        suggestions
    }

    /// Structured rows for the native omnibox dropdown.
    pub fn suggestion_items(&self) -> Vec<Suggestion> {
        let raw = self.url_text.trim();
        if raw.is_empty() || self.select_all {
            return Vec::new();
        }
        let mut items = Vec::new();
        // Always offer exactly what was typed first, as a search or as a URL.
        let looks_like_url = raw.contains("://")
            || (raw.contains('.') && !raw.contains(' '))
            || raw.starts_with("localhost");
        if looks_like_url {
            items.push(Suggestion {
                kind: SuggestionKind::Site,
                title: raw.to_string(),
                detail: "Go to address".to_string(),
                target: raw.to_string(),
            });
        } else {
            items.push(Suggestion {
                kind: SuggestionKind::Search,
                title: raw.to_string(),
                detail: "Search".to_string(),
                target: raw.to_string(),
            });
        }
        let input = raw.to_ascii_lowercase();
        let popular_sites = [
            ("google", "https://google.com"),
            ("youtube", "https://youtube.com"),
            ("github", "https://github.com"),
            ("wikipedia", "https://wikipedia.org"),
            ("rust", "https://rust-lang.org"),
            ("reddit", "https://reddit.com"),
            ("twitter", "https://twitter.com"),
            ("chatgpt", "https://chatgpt.com"),
        ];
        for (keyword, url) in &popular_sites {
            if (keyword.starts_with(&input) || input.contains(keyword))
                && !items.iter().any(|i| i.target == *url)
            {
                items.push(Suggestion {
                    kind: SuggestionKind::Site,
                    title: super::theme::host_of(url),
                    detail: url.to_string(),
                    target: url.to_string(),
                });
            }
        }
        items.truncate(5);
        items
    }

    pub fn render_suggestions_html(&self) -> String {
        let input = self.url_text.trim();
        if input.is_empty() || input.starts_with("http://") || input.starts_with("https://") {
            return String::new();
        }

        let suggestions = self.generate_suggestions();
        if suggestions.is_empty() {
            return String::new();
        }

        let mut html = String::from(
            r#"<div class="suggestions" style="background-color: #111827; border: 1px solid #374151; border-radius: 8px; padding: 4px; margin-top: 4px; box-shadow: 0 8px 24px rgba(0,0,0,0.6);">"#,
        );
        for item in &suggestions {
            html.push_str(&format!(
                r#"<div style="padding: 6px 12px; color: #cbd5e1; font-size: 13px; font-weight: bold; border-bottom: 1px solid #1f2937;">{}</div>"#,
                item
            ));
        }
        html.push_str("</div>");
        html
    }
}
