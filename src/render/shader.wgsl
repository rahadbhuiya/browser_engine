// Kestrel 2D primitive shader.
//
// Every instance is a screen-space quad. `shape.x` selects what the fragment
// shader draws inside that quad:
//
//    0        filled (rounded) rectangle            -- the classic path
//    1        rounded-rectangle outline             (shape.y = stroke width, px)
//    2        soft drop shadow                      (shape.y = blur radius, px)
//    10..     vector icons on a 24x24 design grid   (shape.y = stroke width, px)
//
// Keeping icons as signed-distance functions means they stay perfectly crisp at
// any DPI and can be tinted/animated like any other colour.

struct VertexInput {
    @location(0) position: vec2<f32>,
};

struct InstanceInput {
    @location(1) position: vec2<f32>,
    @location(2) size: vec2<f32>,
    @location(3) color: vec4<f32>,
    @location(4) corner_radius: f32,
    @location(5) shape: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) local_pos: vec2<f32>,
    @location(2) rect_size: vec2<f32>,
    @location(3) corner_radius: f32,
    @location(4) @interpolate(flat) shape: vec2<f32>,
};

struct ViewportUniform {
    size: vec2<f32>,
};

@group(0) @binding(0)
var<uniform> viewport: ViewportUniform;

const PI: f32 = 3.14159265;
// Shadow quads are inflated by SHADOW_PAD * blur on the CPU side (see render/mod.rs).
const SHADOW_PAD: f32 = 1.5;

@vertex
fn vs_main(
    model: VertexInput,
    instance: InstanceInput,
) -> VertexOutput {
    var out: VertexOutput;
    let world_pos = instance.position + model.position * instance.size;
    let ndc_x = (world_pos.x / (viewport.size.x / 2.0)) - 1.0;
    let ndc_y = 1.0 - (world_pos.y / (viewport.size.y / 2.0));
    out.clip_position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.color = instance.color;
    out.local_pos = model.position * instance.size;
    out.rect_size = instance.size;
    out.corner_radius = instance.corner_radius;
    out.shape = instance.shape;
    return out;
}

fn rounded_box_sdf(p: vec2<f32>, size: vec2<f32>, radius: f32) -> f32 {
    let r = min(radius, min(size.x, size.y) * 0.5);
    let q = abs(p - size * 0.5) - size * 0.5 + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// ---------------------------------------------------------------------------
// SDF helpers (all in 24x24 icon units)
// ---------------------------------------------------------------------------

fn sd_seg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
    return length(pa - ba * h);
}

fn sd_ring(p: vec2<f32>, c: vec2<f32>, r: f32) -> f32 {
    return abs(length(p - c) - r);
}

fn sd_box(p: vec2<f32>, c: vec2<f32>, half: vec2<f32>, r: f32) -> f32 {
    let q = abs(p - c) - half + vec2<f32>(r, r);
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn rot(v: vec2<f32>, a: f32) -> vec2<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(c * v.x - s * v.y, s * v.x + c * v.y);
}

fn star_vertex(i: i32) -> vec2<f32> {
    let ang = -PI * 0.5 + f32(i) * PI / 5.0;
    let rad = select(9.6, 4.2, (i % 2) == 1);
    return vec2<f32>(12.0, 12.9) + rad * vec2<f32>(cos(ang), sin(ang));
}

// Signed distance to the 10-point star polygon (negative inside).
fn sd_star(p: vec2<f32>) -> f32 {
    var d = dot(p - star_vertex(0), p - star_vertex(0));
    var s = 1.0;
    var j = 9;
    for (var i = 0; i < 10; i = i + 1) {
        let vi = star_vertex(i);
        let vj = star_vertex(j);
        let e = vj - vi;
        let w = p - vi;
        let b = w - e * clamp(dot(w, e) / dot(e, e), 0.0, 1.0);
        d = min(d, dot(b, b));
        let c1 = p.y >= vi.y;
        let c2 = p.y < vj.y;
        let c3 = e.x * w.y > e.y * w.x;
        if ((c1 && c2 && c3) || (!c1 && !c2 && !c3)) {
            s = -s;
        }
        j = i;
    }
    return s * sqrt(d);
}

fn shield_vertex(i: i32) -> vec2<f32> {
    var pts = array<vec2<f32>, 8>(
        vec2<f32>(12.0, 2.6),
        vec2<f32>(19.5, 5.6),
        vec2<f32>(19.5, 11.0),
        vec2<f32>(16.8, 16.6),
        vec2<f32>(12.0, 21.4),
        vec2<f32>(7.2, 16.6),
        vec2<f32>(4.5, 11.0),
        vec2<f32>(4.5, 5.6),
    );
    return pts[i];
}

// Unsigned distance to the shield outline.
fn sd_shield_outline(p: vec2<f32>) -> f32 {
    var d = 1000.0;
    var j = 7;
    for (var i = 0; i < 8; i = i + 1) {
        d = min(d, sd_seg(p, shield_vertex(j), shield_vertex(i)));
        j = i;
    }
    return d;
}

// Returns the signed distance (in icon units, negative = covered) for `kind`.
fn icon_sdf(kind: i32, p_in: vec2<f32>, sw: f32, spin: f32) -> f32 {
    let h = sw * 0.5;
    var p = p_in;
    var d = 1000.0;

    switch (kind) {
        // Back arrow
        case 10, 11: {
            if (kind == 11) { p.x = 24.0 - p.x; }
            d = min(sd_seg(p, vec2<f32>(19.0, 12.0), vec2<f32>(5.0, 12.0)),
                min(sd_seg(p, vec2<f32>(11.5, 4.8), vec2<f32>(4.8, 12.0)),
                    sd_seg(p, vec2<f32>(4.8, 12.0), vec2<f32>(11.5, 19.2)))) - h;
        }
        // Reload (circular arrow)
        case 12: {
            let c = vec2<f32>(12.0, 12.4);
            let r = 7.0;
            let gap_a = -1.50;
            let gap_b = -0.55;
            let q = p - c;
            let ang = atan2(q.y, q.x);
            var arc = abs(length(q) - r);
            if (ang > gap_a && ang < gap_b) {
                let e1 = c + r * vec2<f32>(cos(gap_a), sin(gap_a));
                let e2 = c + r * vec2<f32>(cos(gap_b), sin(gap_b));
                arc = min(length(p - e1), length(p - e2));
            }
            let t = vec2<f32>(-sin(gap_a), cos(gap_a));
            let e_end = c + r * vec2<f32>(cos(gap_a), sin(gap_a));
            let tip = e_end + t * 1.6;
            let w1 = tip - 5.0 * rot(t, 0.62);
            let w2 = tip - 5.0 * rot(t, -0.62);
            d = min(arc, min(sd_seg(p, tip, w1), sd_seg(p, tip, w2))) - h;
        }
        // Close (X)
        case 13: {
            d = min(sd_seg(p, vec2<f32>(6.0, 6.0), vec2<f32>(18.0, 18.0)),
                    sd_seg(p, vec2<f32>(18.0, 6.0), vec2<f32>(6.0, 18.0))) - h;
        }
        // Plus
        case 14: {
            d = min(sd_seg(p, vec2<f32>(12.0, 5.0), vec2<f32>(12.0, 19.0)),
                    sd_seg(p, vec2<f32>(5.0, 12.0), vec2<f32>(19.0, 12.0))) - h;
        }
        // Star outline
        case 15: {
            d = abs(sd_star(p)) - h;
        }
        // Star filled
        case 16: {
            d = sd_star(p) - 0.5;
        }
        // Shield / shield with check
        case 17, 18: {
            d = sd_shield_outline(p) - h;
            if (kind == 18) {
                d = min(d, min(sd_seg(p, vec2<f32>(8.4, 12.2), vec2<f32>(11.0, 14.8)),
                               sd_seg(p, vec2<f32>(11.0, 14.8), vec2<f32>(15.8, 9.2))) - h);
            }
        }
        // Lock
        case 19: {
            let body = sd_box(p, vec2<f32>(12.0, 16.2), vec2<f32>(6.2, 4.8), 1.7);
            let c = vec2<f32>(12.0, 10.6);
            var sh = 1000.0;
            if (p.y < c.y) {
                sh = abs(length(p - c) - 4.2);
            } else {
                sh = min(sd_seg(p, vec2<f32>(7.8, 10.6), vec2<f32>(7.8, 12.0)),
                         sd_seg(p, vec2<f32>(16.2, 10.6), vec2<f32>(16.2, 12.0)));
            }
            d = min(body, sh - h);
        }
        // Info (i in a circle)
        case 20: {
            let ring = sd_ring(p, vec2<f32>(12.0, 12.0), 9.0) - h;
            let dot_ = length(p - vec2<f32>(12.0, 7.7)) - (h * 0.95 + 0.25);
            let bar = sd_seg(p, vec2<f32>(12.0, 11.0), vec2<f32>(12.0, 16.8)) - h;
            d = min(ring, min(dot_, bar));
        }
        // More (vertical dots)
        case 21: {
            let r = 1.95;
            d = min(length(p - vec2<f32>(12.0, 5.2)) - r,
                min(length(p - vec2<f32>(12.0, 12.0)) - r,
                    length(p - vec2<f32>(12.0, 18.8)) - r));
        }
        // Search
        case 22: {
            d = min(sd_ring(p, vec2<f32>(10.2, 10.2), 6.2),
                    sd_seg(p, vec2<f32>(14.8, 14.8), vec2<f32>(20.0, 20.0))) - h;
        }
        // Code </>
        case 23: {
            d = min(sd_seg(p, vec2<f32>(8.0, 6.5), vec2<f32>(2.8, 12.0)),
                min(sd_seg(p, vec2<f32>(2.8, 12.0), vec2<f32>(8.0, 17.5)),
                min(sd_seg(p, vec2<f32>(16.0, 6.5), vec2<f32>(21.2, 12.0)),
                min(sd_seg(p, vec2<f32>(21.2, 12.0), vec2<f32>(16.0, 17.5)),
                    sd_seg(p, vec2<f32>(13.6, 4.8), vec2<f32>(10.4, 19.2)))))) - h;
        }
        // Clock
        case 24: {
            d = min(sd_ring(p, vec2<f32>(12.0, 12.0), 9.0),
                min(sd_seg(p, vec2<f32>(12.0, 6.6), vec2<f32>(12.0, 12.0)),
                    sd_seg(p, vec2<f32>(12.0, 12.0), vec2<f32>(15.8, 14.2)))) - h;
        }
        // Globe
        case 25: {
            let e = (p - vec2<f32>(12.0, 12.0)) / vec2<f32>(4.2, 9.0);
            let ell = abs(length(e) - 1.0) * 4.2;
            d = min(sd_ring(p, vec2<f32>(12.0, 12.0), 9.0),
                min(sd_seg(p, vec2<f32>(3.0, 12.0), vec2<f32>(21.0, 12.0)), ell)) - h;
        }
        // Check
        case 26: {
            d = min(sd_seg(p, vec2<f32>(5.0, 12.8), vec2<f32>(10.0, 17.8)),
                    sd_seg(p, vec2<f32>(10.0, 17.8), vec2<f32>(19.0, 7.0))) - h;
        }
        // Gear
        case 27: {
            let q = p - vec2<f32>(12.0, 12.0);
            let a = atan2(q.y, q.x);
            let k = round(a / (PI / 4.0)) * (PI / 4.0);
            let rp = rot(q, -k);
            let teeth = sd_seg(rp, vec2<f32>(7.2, 0.0), vec2<f32>(9.4, 0.0));
            d = min(sd_ring(p, vec2<f32>(12.0, 12.0), 5.6),
                min(sd_ring(p, vec2<f32>(12.0, 12.0), 2.3), teeth)) - h;
        }
        // Spinner: ~250 degree arc rotated by `spin` radians.
        case 28: {
            let q = p - vec2<f32>(12.0, 12.0);
            let r = 8.0;
            var a = atan2(q.y, q.x) - spin;
            a = a - 2.0 * PI * floor(a / (2.0 * PI)); // wrap to [0, 2pi)
            let span = 4.4;
            var arc = abs(length(q) - r);
            if (a > span) {
                let e0 = vec2<f32>(12.0, 12.0) + r * vec2<f32>(cos(spin), sin(spin));
                let e1 = vec2<f32>(12.0, 12.0) + r * vec2<f32>(cos(spin + span), sin(spin + span));
                arc = min(length(p - e0), length(p - e1));
            }
            d = arc - h;
        }
        default: {
            d = 1000.0;
        }
    }
    return d;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let kind = i32(round(in.shape.x));
    let param = in.shape.y;

    if (kind == 0) {
        if (in.corner_radius > 0.5) {
            let dist = rounded_box_sdf(in.local_pos, in.rect_size, in.corner_radius);
            let alpha = 1.0 - smoothstep(-0.5, 0.5, dist);
            if (alpha <= 0.001) {
                discard;
            }
            return vec4<f32>(in.color.rgb, in.color.a * alpha);
        }
        return in.color;
    }

    if (kind == 1) {
        // Outline: coverage of the outer shape minus coverage of the inset shape.
        let dist = rounded_box_sdf(in.local_pos, in.rect_size, in.corner_radius);
        let outer = 1.0 - smoothstep(-0.5, 0.5, dist);
        let inner = 1.0 - smoothstep(-0.5, 0.5, dist + param);
        let alpha = clamp(outer - inner, 0.0, 1.0);
        if (alpha <= 0.001) {
            discard;
        }
        return vec4<f32>(in.color.rgb, in.color.a * alpha);
    }

    if (kind == 2) {
        // Soft shadow: the quad is inflated by SHADOW_PAD * blur around the caster.
        let pad = param * SHADOW_PAD;
        let inner_size = in.rect_size - vec2<f32>(pad * 2.0, pad * 2.0);
        let dist = rounded_box_sdf(in.local_pos - vec2<f32>(pad, pad), inner_size, in.corner_radius);
        let t = 1.0 - smoothstep(-param * 0.35, param, dist);
        let alpha = t * t;
        if (alpha <= 0.002) {
            discard;
        }
        return vec4<f32>(in.color.rgb, in.color.a * alpha);
    }

    // Vector icons.
    let ups = 24.0 / max(min(in.rect_size.x, in.rect_size.y), 1.0);
    let u = in.local_pos / in.rect_size * 24.0;
    let d = icon_sdf(kind, u, param * ups, in.corner_radius);
    let alpha = 1.0 - smoothstep(-0.5 * ups, 0.5 * ups, d);
    if (alpha <= 0.002) {
        discard;
    }
    return vec4<f32>(in.color.rgb, in.color.a * alpha);
}
