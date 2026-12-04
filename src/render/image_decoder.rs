use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub struct ImageCache {
    cache: HashMap<String, DecodedImage>,
}

impl ImageCache {
    pub fn new() -> Self {
        ImageCache {
            cache: HashMap::new(),
        }
    }

    pub fn insert(&mut self, url: &str, decoded: DecodedImage) {
        self.cache.insert(url.to_string(), decoded);
    }

    /// Decodes image bytes (PNG, JPEG, WebP, or SVG) into an RGBA8 pixel buffer and caches it by URL.
    pub fn load_from_memory(&mut self, url: &str, bytes: &[u8]) -> Result<&DecodedImage, String> {
        if !self.cache.contains_key(url) {
            let trimmed = std::str::from_utf8(bytes).ok().map(|s| s.trim_start());
            let is_svg = url.to_ascii_lowercase().ends_with(".svg")
                || url.starts_with("data:image/svg+xml")
                || trimmed.is_some_and(|s| s.starts_with("<svg") || s.starts_with("<?xml"));

            let decoded = if is_svg {
                let xml = trimmed.ok_or_else(|| "Invalid UTF-8 in SVG".to_string())?;
                crate::render::svg::rasterize_svg_str(xml)?
            } else {
                let img = image::load_from_memory(bytes)
                    .map_err(|e| format!("Failed to decode image from memory: {:?}", e))?;
                let rgba_img = img.to_rgba8();
                let (width, height) = rgba_img.dimensions();
                DecodedImage {
                    width,
                    height,
                    rgba: rgba_img.into_raw(),
                }
            };
            self.cache.insert(url.to_string(), decoded);
        }
        Ok(self.cache.get(url).unwrap())
    }

    pub fn get(&self, url: &str) -> Option<&DecodedImage> {
        self.cache.get(url)
    }

    pub fn len(&self) -> usize {
        self.cache.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }
}
