use crate::dom::{Dom, ElementData, NodeType};
use crate::render::DecodedImage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rgba {
    r: u8,
    g: u8,
    b: u8,
    a: u8,
}

impl Rgba {
    const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

#[derive(Clone, Copy, Debug)]
struct Pt {
    x: f32,
    y: f32,
}

#[derive(Clone, Copy, Debug)]
struct DrawStyle {
    fill: Option<Rgba>,
    stroke: Option<Rgba>,
    stroke_width: f32,
    tx: f32,
    ty: f32,
}

impl Default for DrawStyle {
    fn default() -> Self {
        Self {
            fill: Some(Rgba::new(0, 0, 0, 255)),
            stroke: None,
            stroke_width: 1.0,
            tx: 0.0,
            ty: 0.0,
        }
    }
}

struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Canvas {
    fn new(width: u32, height: u32) -> Self {
        let w = width.clamp(1, 1024);
        let h = height.clamp(1, 1024);
        Self {
            width: w,
            height: h,
            pixels: vec![0u8; (w as usize) * (h as usize) * 4],
        }
    }

    #[inline]
    fn blend_pixel(&mut self, x: i32, y: i32, color: Rgba) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 || color.a == 0 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        if color.a == 255 {
            self.pixels[idx] = color.r;
            self.pixels[idx + 1] = color.g;
            self.pixels[idx + 2] = color.b;
            self.pixels[idx + 3] = 255;
            return;
        }
        let sa = color.a as f32 / 255.0;
        let da = self.pixels[idx + 3] as f32 / 255.0;
        let out_a = sa + da * (1.0 - sa);
        if out_a <= 0.0 {
            return;
        }
        for c in 0..3 {
            let sc = match c {
                0 => color.r,
                1 => color.g,
                _ => color.b,
            } as f32;
            let dc = self.pixels[idx + c] as f32;
            let out_c = (sc * sa + dc * da * (1.0 - sa)) / out_a;
            self.pixels[idx + c] = out_c.clamp(0.0, 255.0) as u8;
        }
        self.pixels[idx + 3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
    }

    fn fill_polygon(&mut self, contours: &[Vec<Pt>], color: Rgba) {
        if contours.is_empty() {
            return;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for poly in contours {
            for p in poly {
                min_x = min_x.min(p.x);
                min_y = min_y.min(p.y);
                max_x = max_x.max(p.x);
                max_y = max_y.max(p.y);
            }
        }
        if !min_x.is_finite() {
            return;
        }
        let x0 = (min_x.floor() as i32).max(0);
        let y0 = (min_y.floor() as i32).max(0);
        let x1 = (max_x.ceil() as i32).min(self.width as i32 - 1);
        let y1 = (max_y.ceil() as i32).min(self.height as i32 - 1);

        for py in y0..=y1 {
            let sy = py as f32 + 0.5;
            for px in x0..=x1 {
                let sx = px as f32 + 0.5;
                if point_in_contours(sx, sy, contours) {
                    self.blend_pixel(px, py, color);
                }
            }
        }
    }

    fn stroke_contours(&mut self, contours: &[Vec<Pt>], color: Rgba, width: f32) {
        let radius = (width * 0.5).max(0.5);
        for poly in contours {
            if poly.len() < 2 {
                continue;
            }
            for i in 0..(poly.len() - 1) {
                self.draw_thick_segment(poly[i], poly[i + 1], radius, color);
            }
        }
    }

    fn draw_thick_segment(&mut self, a: Pt, b: Pt, radius: f32, color: Rgba) {
        let min_x = (a.x.min(b.x) - radius).floor() as i32;
        let max_x = (a.x.max(b.x) + radius).ceil() as i32;
        let min_y = (a.y.min(b.y) - radius).floor() as i32;
        let max_y = (a.y.max(b.y) + radius).ceil() as i32;
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len_sq = dx * dx + dy * dy;
        let r_sq = radius * radius;

        for py in min_y.max(0)..=max_y.min(self.height as i32 - 1) {
            for px in min_x.max(0)..=max_x.min(self.width as i32 - 1) {
                let p_x = px as f32 + 0.5;
                let p_y = py as f32 + 0.5;
                let t = if len_sq > 1e-6 {
                    (((p_x - a.x) * dx + (p_y - a.y) * dy) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let proj_x = a.x + t * dx;
                let proj_y = a.y + t * dy;
                let dist_sq = (p_x - proj_x) * (p_x - proj_x) + (p_y - proj_y) * (p_y - proj_y);
                if dist_sq <= r_sq {
                    self.blend_pixel(px, py, color);
                }
            }
        }
    }
}

fn point_in_contours(x: f32, y: f32, contours: &[Vec<Pt>]) -> bool {
    let mut inside = false;
    for poly in contours {
        if poly.len() < 3 {
            continue;
        }
        let mut j = poly.len() - 1;
        for i in 0..poly.len() {
            let xi = poly[i].x;
            let yi = poly[i].y;
            let xj = poly[j].x;
            let yj = poly[j].y;
            let intersect =
                ((yi > y) != (yj > y)) && (x < (xj - xi) * (y - yi) / ((yj - yi) + 1e-12) + xi);
            if intersect {
                inside = !inside;
            }
            j = i;
        }
    }
    inside
}

fn parse_svg_color(s: &str, default_color: Option<Rgba>) -> Option<Rgba> {
    let v = s.trim();
    if v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case("transparent") {
        return None;
    }
    if v.eq_ignore_ascii_case("currentColor") {
        return default_color.or(Some(Rgba::new(220, 225, 235, 255)));
    }
    if let Some(hex) = v.strip_prefix('#') {
        if hex.len() == 3 {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            return Some(Rgba::new(r, g, b, 255));
        } else if hex.len() == 6 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            return Some(Rgba::new(r, g, b, 255));
        } else if hex.len() == 8 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            return Some(Rgba::new(r, g, b, a));
        }
    }
    match v.to_ascii_lowercase().as_str() {
        "black" => Some(Rgba::new(0, 0, 0, 255)),
        "white" => Some(Rgba::new(255, 255, 255, 255)),
        "red" => Some(Rgba::new(239, 68, 68, 255)),
        "green" => Some(Rgba::new(34, 197, 94, 255)),
        "blue" => Some(Rgba::new(59, 130, 246, 255)),
        "gray" | "grey" => Some(Rgba::new(148, 163, 184, 255)),
        "yellow" => Some(Rgba::new(250, 204, 21, 255)),
        "orange" => Some(Rgba::new(249, 115, 22, 255)),
        _ => default_color,
    }
}

fn parse_len(s: &str) -> Option<f32> {
    let trimmed = s.trim().trim_end_matches("px");
    trimmed.parse::<f32>().ok()
}

pub fn parse_svg_dimensions(el: &ElementData) -> (u32, u32, f32, f32, f32, f32) {
    let mut vb_x = 0.0f32;
    let mut vb_y = 0.0f32;
    let mut vb_w = 24.0f32;
    let mut vb_h = 24.0f32;
    if let Some(vb) = el
        .get_attribute("viewBox")
        .or_else(|| el.get_attribute("viewbox"))
    {
        let nums: Vec<f32> = vb
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
            vb_x = nums[0];
            vb_y = nums[1];
            vb_w = nums[2];
            vb_h = nums[3];
        }
    }
    let w = el
        .get_attribute("width")
        .and_then(parse_len)
        .unwrap_or(vb_w)
        .clamp(1.0, 1024.0) as u32;
    let h = el
        .get_attribute("height")
        .and_then(parse_len)
        .unwrap_or(vb_h)
        .clamp(1.0, 1024.0) as u32;
    (w, h, vb_x, vb_y, vb_w, vb_h)
}

fn parse_translate(transform: &str) -> (f32, f32) {
    if let Some(start) = transform.find("translate(") {
        let rest = &transform[start + 10..];
        if let Some(end) = rest.find(')') {
            let nums: Vec<f32> = rest[..end]
                .split(|c: char| c.is_ascii_whitespace() || c == ',')
                .filter(|s| !s.is_empty())
                .filter_map(|s| s.parse::<f32>().ok())
                .collect();
            if nums.len() >= 2 {
                return (nums[0], nums[1]);
            } else if nums.len() == 1 {
                return (nums[0], 0.0);
            }
        }
    }
    (0.0, 0.0)
}

fn inherit_style(parent: DrawStyle, el: &ElementData) -> DrawStyle {
    let mut style = parent;
    if let Some(fill) = el.get_attribute("fill") {
        style.fill = parse_svg_color(fill, style.fill);
    }
    if let Some(stroke) = el.get_attribute("stroke") {
        style.stroke = parse_svg_color(stroke, style.stroke);
    }
    if let Some(sw) = el.get_attribute("stroke-width").and_then(parse_len) {
        style.stroke_width = sw.max(0.5);
    }
    if let Some(tr) = el.get_attribute("transform") {
        let (dx, dy) = parse_translate(tr);
        style.tx += dx;
        style.ty += dy;
    }
    style
}

fn tokenize_path(d: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = d.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_whitespace() || c == ',' {
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() {
            tokens.push(c.to_string());
            i += 1;
            continue;
        }
        let start = i;
        if c == '-' || c == '+' {
            i += 1;
        }
        let mut seen_dot = false;
        while i < chars.len() {
            let ch = chars[i];
            if ch.is_ascii_digit() {
                i += 1;
            } else if ch == '.' && !seen_dot {
                seen_dot = true;
                i += 1;
            } else if (ch == 'e' || ch == 'E') && i + 1 < chars.len() {
                i += 1;
                if chars[i] == '-' || chars[i] == '+' {
                    i += 1;
                }
            } else {
                break;
            }
        }
        if i > start {
            tokens.push(chars[start..i].iter().collect());
        } else {
            i += 1;
        }
    }
    tokens
}

fn parse_path_contours(d: &str) -> Vec<Vec<Pt>> {
    let tokens = tokenize_path(d);
    let mut contours: Vec<Vec<Pt>> = Vec::new();
    let mut current: Vec<Pt> = Vec::new();
    let mut cur_x = 0.0f32;
    let mut cur_y = 0.0f32;
    let mut start_x = 0.0f32;
    let mut start_y = 0.0f32;
    let mut cmd = ' ';
    let mut i = 0;

    let next_num = |idx: &mut usize| -> Option<f32> {
        if *idx < tokens.len() {
            if let Ok(v) = tokens[*idx].parse::<f32>() {
                *idx += 1;
                return Some(v);
            }
        }
        None
    };

    while i < tokens.len() {
        if tokens[i].len() == 1 && tokens[i].chars().next().unwrap().is_ascii_alphabetic() {
            cmd = tokens[i].chars().next().unwrap();
            i += 1;
        }
        match cmd {
            'M' | 'm' => {
                if let (Some(x), Some(y)) = (next_num(&mut i), next_num(&mut i)) {
                    if !current.is_empty() {
                        contours.push(current);
                        current = Vec::new();
                    }
                    if cmd == 'm' {
                        cur_x += x;
                        cur_y += y;
                    } else {
                        cur_x = x;
                        cur_y = y;
                    }
                    start_x = cur_x;
                    start_y = cur_y;
                    current.push(Pt { x: cur_x, y: cur_y });
                    cmd = if cmd == 'm' { 'l' } else { 'L' };
                } else {
                    break;
                }
            }
            'L' | 'l' => {
                if let (Some(x), Some(y)) = (next_num(&mut i), next_num(&mut i)) {
                    if cmd == 'l' {
                        cur_x += x;
                        cur_y += y;
                    } else {
                        cur_x = x;
                        cur_y = y;
                    }
                    current.push(Pt { x: cur_x, y: cur_y });
                } else {
                    break;
                }
            }
            'H' | 'h' => {
                if let Some(x) = next_num(&mut i) {
                    cur_x = if cmd == 'h' { cur_x + x } else { x };
                    current.push(Pt { x: cur_x, y: cur_y });
                } else {
                    break;
                }
            }
            'V' | 'v' => {
                if let Some(y) = next_num(&mut i) {
                    cur_y = if cmd == 'v' { cur_y + y } else { y };
                    current.push(Pt { x: cur_x, y: cur_y });
                } else {
                    break;
                }
            }
            'Q' | 'q' => {
                if let (Some(cx), Some(cy), Some(ex), Some(ey)) = (
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                ) {
                    let (ax, ay, bx, by) = if cmd == 'q' {
                        (cur_x + cx, cur_y + cy, cur_x + ex, cur_y + ey)
                    } else {
                        (cx, cy, ex, ey)
                    };
                    for step in 1..=8 {
                        let t = step as f32 / 8.0;
                        let u = 1.0 - t;
                        let px = u * u * cur_x + 2.0 * u * t * ax + t * t * bx;
                        let py = u * u * cur_y + 2.0 * u * t * ay + t * t * by;
                        current.push(Pt { x: px, y: py });
                    }
                    cur_x = bx;
                    cur_y = by;
                } else {
                    break;
                }
            }
            'C' | 'c' => {
                if let (Some(c1x), Some(c1y), Some(c2x), Some(c2y), Some(ex), Some(ey)) = (
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                    next_num(&mut i),
                ) {
                    let (x1, y1, x2, y2, x3, y3) = if cmd == 'c' {
                        (
                            cur_x + c1x,
                            cur_y + c1y,
                            cur_x + c2x,
                            cur_y + c2y,
                            cur_x + ex,
                            cur_y + ey,
                        )
                    } else {
                        (c1x, c1y, c2x, c2y, ex, ey)
                    };
                    for step in 1..=10 {
                        let t = step as f32 / 10.0;
                        let u = 1.0 - t;
                        let px = u * u * u * cur_x
                            + 3.0 * u * u * t * x1
                            + 3.0 * u * t * t * x2
                            + t * t * t * x3;
                        let py = u * u * u * cur_y
                            + 3.0 * u * u * t * y1
                            + 3.0 * u * t * t * y2
                            + t * t * t * y3;
                        current.push(Pt { x: px, y: py });
                    }
                    cur_x = x3;
                    cur_y = y3;
                } else {
                    break;
                }
            }
            'Z' | 'z' => {
                cur_x = start_x;
                cur_y = start_y;
                current.push(Pt { x: cur_x, y: cur_y });
                contours.push(current);
                current = Vec::new();
            }
            _ => {
                i += 1;
            }
        }
    }
    if !current.is_empty() {
        contours.push(current);
    }
    contours
}

fn scale_contours(
    contours: &mut [Vec<Pt>],
    tx: f32,
    ty: f32,
    vb_x: f32,
    vb_y: f32,
    sx: f32,
    sy: f32,
) {
    for poly in contours {
        for p in poly {
            p.x = (p.x + tx - vb_x) * sx;
            p.y = (p.y + ty - vb_y) * sy;
        }
    }
}

fn render_dom_svg_node(
    dom: &Dom,
    node_id: usize,
    parent_style: DrawStyle,
    vb: (f32, f32, f32, f32),
    canvas: &mut Canvas,
) {
    let NodeType::Element(el) = &dom.nodes[node_id].node_type else {
        return;
    };
    let style = inherit_style(parent_style, el);
    let sx = canvas.width as f32 / vb.2;
    let sy = canvas.height as f32 / vb.3;
    let tag = el.tag.to_ascii_lowercase();

    let mut contours: Vec<Vec<Pt>> = Vec::new();
    match tag.as_str() {
        "rect" => {
            let x = el.get_attribute("x").and_then(parse_len).unwrap_or(0.0);
            let y = el.get_attribute("y").and_then(parse_len).unwrap_or(0.0);
            let w = el.get_attribute("width").and_then(parse_len).unwrap_or(0.0);
            let h = el
                .get_attribute("height")
                .and_then(parse_len)
                .unwrap_or(0.0);
            if w > 0.0 && h > 0.0 {
                contours.push(vec![
                    Pt { x, y },
                    Pt { x: x + w, y },
                    Pt { x: x + w, y: y + h },
                    Pt { x, y: y + h },
                    Pt { x, y },
                ]);
            }
        }
        "circle" => {
            let cx = el.get_attribute("cx").and_then(parse_len).unwrap_or(0.0);
            let cy = el.get_attribute("cy").and_then(parse_len).unwrap_or(0.0);
            let r = el.get_attribute("r").and_then(parse_len).unwrap_or(0.0);
            if r > 0.0 {
                let mut ring = Vec::with_capacity(33);
                for k in 0..=32 {
                    let ang = (k as f32 / 32.0) * std::f32::consts::TAU;
                    ring.push(Pt {
                        x: cx + r * ang.cos(),
                        y: cy + r * ang.sin(),
                    });
                }
                contours.push(ring);
            }
        }
        "polygon" => {
            if let Some(pts_str) = el.get_attribute("points") {
                let nums: Vec<f32> = pts_str
                    .split(|c: char| c.is_ascii_whitespace() || c == ',')
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| s.parse::<f32>().ok())
                    .collect();
                let mut ring = Vec::new();
                for pair in nums.chunks_exact(2) {
                    ring.push(Pt {
                        x: pair[0],
                        y: pair[1],
                    });
                }
                if let Some(&first) = ring.first() {
                    ring.push(first);
                    contours.push(ring);
                }
            }
        }
        "path" => {
            if let Some(d) = el.get_attribute("d") {
                contours = parse_path_contours(d);
            }
        }
        _ => {}
    }

    if !contours.is_empty() {
        scale_contours(&mut contours, style.tx, style.ty, vb.0, vb.1, sx, sy);
        if let Some(fill) = style.fill {
            canvas.fill_polygon(&contours, fill);
        }
        if let Some(stroke) = style.stroke {
            canvas.stroke_contours(&contours, stroke, style.stroke_width * sx.min(sy));
        }
    }

    for &child in &dom.nodes[node_id].children {
        render_dom_svg_node(dom, child, style, vb, canvas);
    }
}

pub fn rasterize_dom_svg(dom: &Dom, svg_node_id: usize) -> Option<DecodedImage> {
    let NodeType::Element(el) = &dom.nodes.get(svg_node_id)?.node_type else {
        return None;
    };
    if !el.tag.eq_ignore_ascii_case("svg") {
        return None;
    }
    let (w, h, vb_x, vb_y, vb_w, vb_h) = parse_svg_dimensions(el);
    let mut canvas = Canvas::new(w, h);
    let root_style = inherit_style(DrawStyle::default(), el);
    for &child in &dom.nodes[svg_node_id].children {
        render_dom_svg_node(
            dom,
            child,
            root_style,
            (vb_x, vb_y, vb_w, vb_h),
            &mut canvas,
        );
    }
    Some(DecodedImage {
        width: canvas.width,
        height: canvas.height,
        rgba: canvas.pixels,
    })
}

pub fn rasterize_svg_str(svg_xml: &str) -> Result<DecodedImage, String> {
    let tokens = crate::html::Tokenizer::new(svg_xml).tokenize();
    let dom = crate::dom::build_dom(tokens);
    for (idx, node) in dom.nodes.iter().enumerate() {
        if let NodeType::Element(el) = &node.node_type {
            if el.tag.eq_ignore_ascii_case("svg") {
                return rasterize_dom_svg(&dom, idx)
                    .ok_or_else(|| "Failed to rasterize <svg> node".to_string());
            }
        }
    }
    Err("No <svg> element found in SVG input".to_string())
}
