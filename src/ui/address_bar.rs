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
    /// Caret position, in chars.
    pub cursor: usize,
    /// Other end of the selection (in chars) while one exists.
    pub anchor: Option<usize>,
}

fn char_count(s: &str) -> usize {
    s.chars().count()
}

fn byte_at(s: &str, char_idx: usize) -> usize {
    s.char_indices().nth(char_idx).map(|(b, _)| b).unwrap_or(s.len())
}

impl AddressBar {
    pub fn new(initial_url: &str) -> Self {
        AddressBar {
            url_text: initial_url.to_string(),
            is_focused: false,
            cursor: char_count(initial_url),
            anchor: None,
        }
    }

    fn len(&self) -> usize {
        char_count(&self.url_text)
    }

    /// Focus the omnibox with its whole text selected (click / Ctrl+L).
    pub fn focus_select_all(&mut self) {
        self.is_focused = true;
        self.select_all();
    }

    pub fn blur(&mut self) {
        self.is_focused = false;
        self.anchor = None;
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.len();
        if self.cursor == 0 {
            self.anchor = None;
        }
    }

    /// Selection as an ordered (start, end) char range, if non-empty.
    pub fn selection(&self) -> Option<(usize, usize)> {
        match self.anchor {
            Some(a) if a != self.cursor => Some((a.min(self.cursor), a.max(self.cursor))),
            _ => None,
        }
    }

    pub fn all_selected(&self) -> bool {
        self.selection() == Some((0, self.len()))
    }

    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection()?;
        Some(self.url_text[byte_at(&self.url_text, a)..byte_at(&self.url_text, b)].to_string())
    }

    /// Removes the selection; returns true if something was removed.
    pub fn delete_selection(&mut self) -> bool {
        if let Some((a, b)) = self.selection() {
            let (ba, bb) = (byte_at(&self.url_text, a), byte_at(&self.url_text, b));
            self.url_text.replace_range(ba..bb, "");
            self.cursor = a;
            self.anchor = None;
            true
        } else {
            self.anchor = None;
            false
        }
    }

    pub fn insert_char(&mut self, c: char) {
        if c.is_control() {
            return;
        }
        self.delete_selection();
        let b = byte_at(&self.url_text, self.cursor);
        self.url_text.insert(b, c);
        self.cursor += 1;
    }

    /// Pastes text: newlines/tabs become spaces, other control chars dropped.
    pub fn insert_str(&mut self, text: &str) {
        let cleaned: String = text
            .chars()
            .filter_map(|c| match c {
                '\n' | '\r' | '\t' => Some(' '),
                c if c.is_control() => None,
                c => Some(c),
            })
            .collect();
        if cleaned.is_empty() {
            return;
        }
        self.delete_selection();
        let b = byte_at(&self.url_text, self.cursor);
        self.url_text.insert_str(b, &cleaned);
        self.cursor += char_count(&cleaned);
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() || self.cursor == 0 {
            return;
        }
        let b = byte_at(&self.url_text, self.cursor - 1);
        self.url_text.remove(b);
        self.cursor -= 1;
    }

    pub fn delete(&mut self) {
        if self.delete_selection() || self.cursor >= self.len() {
            return;
        }
        let b = byte_at(&self.url_text, self.cursor);
        self.url_text.remove(b);
    }

    /// Ctrl+Backspace / Ctrl+Delete: remove a word.
    pub fn delete_word(&mut self, forward: bool) {
        if self.delete_selection() {
            return;
        }
        let target = if forward { self.word_right(self.cursor) } else { self.word_left(self.cursor) };
        self.anchor = Some(self.cursor);
        self.cursor = target;
        self.delete_selection();
    }

    fn word_left(&self, from: usize) -> usize {
        let chars: Vec<char> = self.url_text.chars().collect();
        let mut i = from.min(chars.len());
        while i > 0 && !chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
        while i > 0 && chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
        i
    }

    fn word_right(&self, from: usize) -> usize {
        let chars: Vec<char> = self.url_text.chars().collect();
        let mut i = from.min(chars.len());
        while i < chars.len() && !chars[i].is_alphanumeric() {
            i += 1;
        }
        while i < chars.len() && chars[i].is_alphanumeric() {
            i += 1;
        }
        i
    }

    fn move_to(&mut self, pos: usize, extend: bool) {
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = pos.min(self.len());
    }

    pub fn move_left(&mut self, extend: bool, word: bool) {
        if !extend {
            if let Some((a, _)) = self.selection() {
                self.move_to(a, false);
                return;
            }
        }
        let pos = if word { self.word_left(self.cursor) } else { self.cursor.saturating_sub(1) };
        self.move_to(pos, extend);
    }

    pub fn move_right(&mut self, extend: bool, word: bool) {
        if !extend {
            if let Some((_, b)) = self.selection() {
                self.move_to(b, false);
                return;
            }
        }
        let pos = if word { self.word_right(self.cursor) } else { self.cursor + 1 };
        self.move_to(pos, extend);
    }

    pub fn home(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    pub fn end(&mut self, extend: bool) {
        self.move_to(self.len(), extend);
    }

    /// Mouse: place the caret (shift extends the selection).
    pub fn set_cursor(&mut self, pos: usize, extend: bool) {
        self.move_to(pos, extend);
    }

    /// Replaces the text (navigation, tab switch). Drops focus/selection.
    pub fn set_text(&mut self, text: &str) {
        self.url_text = text.to_string();
        self.cursor = self.len();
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
        if raw.is_empty() || self.all_selected() {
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

#[cfg(test)]
mod editor_tests {
    use super::*;

    fn bar(t: &str) -> AddressBar {
        let mut b = AddressBar::new(t);
        b.is_focused = true;
        b
    }

    #[test]
    fn typing_replaces_selection() {
        let mut b = bar("hello");
        b.select_all();
        b.insert_char('x');
        assert_eq!(b.url_text, "x");
        assert_eq!(b.cursor, 1);
    }

    #[test]
    fn caret_editing_in_middle() {
        let mut b = bar("abcd");
        b.move_left(false, false);
        b.move_left(false, false);
        b.insert_char('X');
        assert_eq!(b.url_text, "abXcd");
        b.backspace();
        b.delete();
        assert_eq!(b.url_text, "abd");
    }

    #[test]
    fn shift_selection_and_text() {
        let mut b = bar("hello world");
        b.home(false);
        b.move_right(true, true);
        assert_eq!(b.selected_text().as_deref(), Some("hello"));
        b.move_right(false, false);
        assert_eq!(b.selection(), None);
        assert_eq!(b.cursor, 5);
    }

    #[test]
    fn word_delete_and_unicode() {
        let mut b = bar("héllo wörld");
        b.delete_word(false);
        assert_eq!(b.url_text, "héllo ");
        b.backspace();
        b.backspace();
        assert_eq!(b.url_text, "héll");
    }

    #[test]
    fn paste_strips_newlines() {
        let mut b = bar("ab");
        b.move_left(false, false);
        b.insert_str("x\ny");
        assert_eq!(b.url_text, "ax yb");
        assert_eq!(b.cursor, 4);
    }
}
