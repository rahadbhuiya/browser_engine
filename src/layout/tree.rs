//! Layout tree construction: Block and Anonymous layout boxes.

use std::collections::HashMap;

use crate::dom::{Dom, NodeType};
use crate::style::ComputedStyle;

use super::box_model::Dimensions;

const INLINE_TAGS: &[&str] = &[
    "span", "a", "b", "i", "em", "strong", "code", "small", "label", "abbr",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BoxType {
    Block(usize), // index into Dom::nodes
    Anonymous,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImageBoxData {
    pub src: String,
    pub alt: String,
    pub width: Option<f32>,
    pub height: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct LayoutBox {
    pub dimensions: Dimensions,
    pub box_type: BoxType,
    pub children: Vec<LayoutBox>,
    /// Only set on Anonymous boxes: the flattened inline text they contain.
    pub text_content: Option<String>,
    /// Hyperlink destination URL if this box represents an <a> anchor element.
    pub link_url: Option<String>,
    /// Image metadata if this box represents an <img> element.
    pub image_data: Option<ImageBoxData>,
}

impl LayoutBox {
    pub fn new(box_type: BoxType) -> Self {
        LayoutBox {
            dimensions: Dimensions::default(),
            box_type,
            children: vec![],
            text_content: None,
            link_url: None,
            image_data: None,
        }
    }
    pub fn new_block(node_idx: usize) -> Self {
        LayoutBox::new(BoxType::Block(node_idx))
    }
    pub fn new_anonymous_text(text: String) -> Self {
        LayoutBox {
            dimensions: Dimensions::default(),
            box_type: BoxType::Anonymous,
            children: vec![],
            text_content: Some(text),
            link_url: None,
            image_data: None,
        }
    }
    pub fn new_inline_link(text: String, href: String) -> Self {
        LayoutBox {
            dimensions: Dimensions::default(),
            box_type: BoxType::Anonymous,
            children: vec![],
            text_content: Some(text),
            link_url: Some(href),
            image_data: None,
        }
    }

    /// Recursively performs 2D point hit-testing against this box and its children.
    /// Traverses children in reverse document order (top-most rendered first)
    /// and returns the innermost LayoutBox whose border-box contains (x, y).
    pub fn hit_test(&self, x: f32, y: f32) -> Option<&LayoutBox> {
        for child in self.children.iter().rev() {
            if let Some(hit) = child.hit_test(x, y) {
                return Some(hit);
            }
        }
        if self.dimensions.border_box().contains(x, y) {
            Some(self)
        } else {
            None
        }
    }

    /// Recursively hit-tests this layout tree to find the hyperlink target URL (href)
    /// at viewport coordinates (x, y).
    pub fn hit_test_link(&self, x: f32, y: f32) -> Option<&str> {
        for child in self.children.iter().rev() {
            if let Some(url) = child.hit_test_link(x, y) {
                return Some(url);
            }
        }
        if self.dimensions.border_box().contains(x, y) {
            if let Some(ref url) = self.link_url {
                return Some(url.as_str());
            }
        }
        None
    }
    /// Returns the total rendered document height in CSS pixels.
    /// Used to compute the maximum scroll offset: max_scroll = doc_height - viewport_height.
    pub fn total_document_height(&self) -> f32 {
        let mb = self.dimensions.margin_box();
        let mut max_y = mb.y + mb.height;
        for child in &self.children {
            let child_max = child.total_document_height();
            if child_max > max_y {
                max_y = child_max;
            }
        }
        max_y
    }
}

pub fn is_non_rendered_tag(dom: &Dom, node_idx: usize) -> bool {
    if let NodeType::Element(el) = &dom.nodes[node_idx].node_type {
        matches!(
            el.tag.to_ascii_lowercase().as_str(),
            "head" | "style" | "script" | "title" | "meta" | "link" | "noscript" | "template"
        )
    } else {
        false
    }
}

fn is_block_level(dom: &Dom, node_idx: usize, styles: &HashMap<usize, ComputedStyle>) -> bool {
    if let Some(style) = styles.get(&node_idx) {
        if let Some(display) = style.get("display") {
            return display != "inline" && display != "none";
        }
    }
    match dom.element_at(node_idx) {
        Some(el) => !INLINE_TAGS.contains(&el.tag.as_str()),
        None => true,
    }
}

fn is_display_none(dom: &Dom, node_idx: usize, styles: &HashMap<usize, ComputedStyle>) -> bool {
    if is_non_rendered_tag(dom, node_idx) {
        return true;
    }
    if let NodeType::Element(el) = &dom.nodes[node_idx].node_type {
        if el.get_attribute("hidden").is_some()
            || el.get_attribute("aria-hidden") == Some("true")
            || el
                .classes
                .iter()
                .any(|c| c == "d-none" || c == "hidden" || c == "is-hidden")
        {
            return true;
        }
    }
    styles
        .get(&node_idx)
        .and_then(|s| s.get("display"))
        .map(|d| d == "none")
        .unwrap_or(false)
}

/// Recursively appends this node's rendered text (and its inline
/// descendants' text) onto `buf`, used to flatten inline content into a
/// single anonymous run.
fn collect_inline_text(dom: &Dom, node_idx: usize, buf: &mut String) {
    if is_non_rendered_tag(dom, node_idx) {
        return;
    }
    match &dom.nodes[node_idx].node_type {
        NodeType::Text(t) => buf.push_str(t),
        NodeType::Element(_) => {
            for &child in &dom.nodes[node_idx].children {
                collect_inline_text(dom, child, buf);
            }
        }
        _ => {}
    }
}

pub fn build_layout_tree(
    dom: &Dom,
    styles: &HashMap<usize, ComputedStyle>,
    node_idx: usize,
) -> Option<LayoutBox> {
    let is_container = matches!(
        dom.nodes[node_idx].node_type,
        NodeType::Element(_) | NodeType::Document
    );
    if !is_container {
        return None;
    }
    if is_display_none(dom, node_idx, styles) {
        return None;
    }

    let mut layout_box = LayoutBox::new_block(node_idx);

    if let NodeType::Element(el) = &dom.nodes[node_idx].node_type {
        if el.tag.eq_ignore_ascii_case("a") {
            if let Some(href) = el.get_attribute("href") {
                layout_box.link_url = Some(href.to_string());
            }
        } else if el.tag.eq_ignore_ascii_case("img") {
            let src = el.get_attribute("src").unwrap_or("").to_string();
            let alt = el.get_attribute("alt").unwrap_or("").to_string();
            let width = el
                .get_attribute("width")
                .and_then(|w| w.trim().parse::<f32>().ok());
            let height = el
                .get_attribute("height")
                .and_then(|h| h.trim().parse::<f32>().ok());
            layout_box.image_data = Some(ImageBoxData {
                src,
                alt,
                width,
                height,
            });
        } else if el.tag.eq_ignore_ascii_case("svg") {
            let (w, h, _, _, _, _) = crate::render::svg::parse_svg_dimensions(el);
            layout_box.image_data = Some(ImageBoxData {
                src: format!("svg://{}", node_idx),
                alt: String::new(),
                width: Some(w as f32),
                height: Some(h as f32),
            });
        }
    }

    let is_svg_self = matches!(
        &dom.nodes[node_idx].node_type,
        NodeType::Element(el) if el.tag.eq_ignore_ascii_case("svg")
    );
    let mut pending_inline = String::new();

    if !is_svg_self {
        for &child_idx in &dom.nodes[node_idx].children {
            match &dom.nodes[child_idx].node_type {
                NodeType::Text(t) => {
                    if !t.trim().is_empty() {
                        pending_inline.push_str(t);
                    }
                }
                NodeType::Element(el) => {
                    if is_display_none(dom, child_idx, styles) {
                        continue;
                    }
                    if is_block_level(dom, child_idx, styles) {
                        flush_inline_run(&mut pending_inline, &mut layout_box);
                        if let Some(child_box) = build_layout_tree(dom, styles, child_idx) {
                            layout_box.children.push(child_box);
                        }
                    } else if el.tag.eq_ignore_ascii_case("a") {
                        flush_inline_run(&mut pending_inline, &mut layout_box);
                        let mut link_text = String::new();
                        collect_inline_text(dom, child_idx, &mut link_text);
                        let href = el.get_attribute("href").unwrap_or("").to_string();
                        let link_box = LayoutBox::new_inline_link(link_text, href);
                        layout_box.children.push(link_box);
                    } else if el.tag.eq_ignore_ascii_case("img")
                        || el.tag.eq_ignore_ascii_case("svg")
                    {
                        flush_inline_run(&mut pending_inline, &mut layout_box);
                        if let Some(img_box) = build_layout_tree(dom, styles, child_idx) {
                            layout_box.children.push(img_box);
                        }
                    } else {
                        collect_inline_text(dom, child_idx, &mut pending_inline);
                    }
                }
                _ => {}
            }
        }
    }
    flush_inline_run(&mut pending_inline, &mut layout_box);

    Some(layout_box)
}

fn flush_inline_run(pending_inline: &mut String, layout_box: &mut LayoutBox) {
    if !pending_inline.trim().is_empty() {
        let mut text_box = LayoutBox::new_anonymous_text(std::mem::take(pending_inline));
        if layout_box.link_url.is_some() {
            text_box.link_url = layout_box.link_url.clone();
        }
        layout_box.children.push(text_box);
    } else {
        pending_inline.clear();
    }
}
