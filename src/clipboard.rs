//! System clipboard access with an in-process fallback (headless / no display).

use std::cell::RefCell;

thread_local! {
    // The handle must outlive the copy on X11/Wayland, so keep one around.
    static SYSTEM: RefCell<Option<arboard::Clipboard>> = RefCell::new(None);
    static FALLBACK: RefCell<String> = RefCell::new(String::new());
}

pub fn set_text(text: &str) {
    FALLBACK.with(|f| *f.borrow_mut() = text.to_string());
    SYSTEM.with(|s| {
        let mut s = s.borrow_mut();
        if s.is_none() {
            *s = arboard::Clipboard::new().ok();
        }
        if let Some(cb) = s.as_mut() {
            let _ = cb.set_text(text.to_string());
        }
    });
}

pub fn get_text() -> Option<String> {
    let sys = SYSTEM.with(|s| {
        let mut s = s.borrow_mut();
        if s.is_none() {
            *s = arboard::Clipboard::new().ok();
        }
        s.as_mut().and_then(|cb| cb.get_text().ok())
    });
    sys.filter(|t| !t.is_empty()).or_else(|| {
        let f = FALLBACK.with(|f| f.borrow().clone());
        if f.is_empty() { None } else { Some(f) }
    })
}
