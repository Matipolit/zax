// One pipeline for everything zax draws: each instance is a quad, either a rounded rectangle
// (filled or a border) worked out by its signed distance, a glyph sampled from the atlas, or a
// shadow: a rounded rectangle blurred by a Gaussian, worked out in closed form.
// Positions are physical pixels; colors are straight RGBA, premultiplied here.

struct Push {
    viewport: vec2<f32>,
    atlas_size: vec2<f32>,
}

var<immediate> pc: Push;

@group(0) @binding(0) var atlas_tex: texture_2d<f32>;
@group(0) @binding(1) var atlas_smp: sampler;
// A picture's texture (premultiplied, with its smaller copies) and its trilinear sampler.
@group(0) @binding(2) var image_tex: texture_2d<f32>;
@group(0) @binding(3) var image_smp: sampler;

struct Inst {
    @location(0) rect: vec4<f32>,   // x0, y0, x1, y1
    @location(1) color: vec4<f32>,
    @location(2) uv: vec4<f32>,     // atlas pixels: x0, y0, x1, y1; a shadow's shape
    @location(3) params: vec4<f32>, // radius (a segment's half width), border width (0: filled) or a shadow's sigma, kind (0 rect, 1 glyph, 2 shadow, 3 segment: its ends in uv, 4 picture: the part of its texture in uv, 0 to 1, 5 gradient: its bottom colour in uv), a glyph's turn (radians) or, for a rect, 1: a radius per corner in uv (top-left, top-right, bottom-right, bottom-left)
    @location(4) clip: vec4<f32>,   // x0, y0, x1, y1: only this part is drawn
}

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) px: vec2<f32>,
    @location(1) @interpolate(flat) rect: vec4<f32>,
    @location(2) @interpolate(flat) color: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) @interpolate(flat) params: vec4<f32>,
    @location(5) @interpolate(flat) shape: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: Inst) -> VOut {
    // A triangle strip of four corners, of the part of the quad within its clip. The shape (and
    // a glyph's texture coordinates) still follow the whole quad.
    let corner = vec2<f32>(f32(vi & 1u), f32((vi >> 1u) & 1u));
    let lo = max(inst.rect.xy, inst.clip.xy);
    let hi = max(lo, min(inst.rect.zw, inst.clip.zw));
    let p = mix(lo, hi, corner);
    let t = (p - inst.rect.xy) / max(inst.rect.zw - inst.rect.xy, vec2<f32>(1e-6, 1e-6));
    var out: VOut;
    out.pos = vec4<f32>(p / pc.viewport * 2.0 - 1.0, 0.0, 1.0);
    out.px = p;
    out.rect = inst.rect;
    out.color = inst.color;
    out.uv = mix(inst.uv.xy, inst.uv.zw, t) / pc.atlas_size;
    out.params = inst.params;
    out.shape = inst.uv;
    return out;
}

fn gaussian(x: f32, sigma: f32) -> f32 {
    return exp(-(x * x) / (2.0 * sigma * sigma)) / (2.5066283 * sigma);
}

// erf, to about 5e-4 (Abramowitz and Stegun 7.1.27).
fn erf2(x: vec2<f32>) -> vec2<f32> {
    let s = sign(x);
    let a = abs(x);
    var r = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    r = r * r;
    return s - s / (r * r);
}

// A row of the blurred box at height `y`: the Gaussian along x integrated over the row's span,
// which the corners narrow.
fn shadow_row(x: f32, y: f32, sigma: f32, corner: f32, half: vec2<f32>) -> f32 {
    let delta = min(half.y - corner - abs(y), 0.0);
    let curved = half.x - corner + sqrt(max(0.0, corner * corner - delta * delta));
    let integral = 0.5 + 0.5 * erf2((x + vec2<f32>(-curved, curved)) * (0.70710678 / sigma));
    return integral.y - integral.x;
}

// Evan Wallace's rounded-box shadow: the rows above, weighted by the Gaussian along y, sampled
// four times over the three sigmas around the pixel.
fn box_shadow(lo: vec2<f32>, hi: vec2<f32>, p: vec2<f32>, sigma: f32, radius: f32) -> f32 {
    let center = (lo + hi) * 0.5;
    let half = (hi - lo) * 0.5;
    let q = p - center;
    let corner = min(radius, min(half.x, half.y));
    let low = q.y - half.y;
    let high = q.y + half.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    // Not `step`: naga took a local of that name for the builtin, and the shadow came out empty.
    let dy = (end - start) / 4.0;
    var y = start + dy * 0.5;
    var value = 0.0;
    for (var i = 0; i < 4; i++) {
        value += shadow_row(q.x, q.y - y, sigma, corner, half) * gaussian(y, sigma) * dy;
        y += dy;
    }
    return value;
}

// How much of the pixel at `px` a rounded box `rect` (corners `radius`) covers.
fn rounded_cover(px: vec2<f32>, rect: vec4<f32>, radius: f32) -> f32 {
    let half = (rect.zw - rect.xy) * 0.5;
    let center = (rect.xy + rect.zw) * 0.5;
    let r = min(radius, min(half.x, half.y));
    let q = abs(px - center) - half + vec2<f32>(r, r);
    let d = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
    return clamp(0.5 - d, 0.0, 1.0);
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4<f32> {
    if in.params.z > 4.5 {
        // A gradient from top to bottom, premultiplied.
        let t = clamp((in.px.y - in.rect.y) / max(in.rect.w - in.rect.y, 1e-6), 0.0, 1.0);
        let c = mix(in.color, in.shape, t);
        let a = c.a * rounded_cover(in.px, in.rect, in.params.x);
        return vec4<f32>(c.rgb * a, a);
    }
    if in.params.z > 3.5 {
        // A picture, premultiplied: where this pixel falls in the part of it shown, sampled
        // with derivatives worked out from the quad (not dpdx: this branch isn't uniform).
        let size = max(in.rect.zw - in.rect.xy, vec2<f32>(1e-6, 1e-6));
        let t = (in.px - in.rect.xy) / size;
        let uv = mix(in.shape.xy, in.shape.zw, t);
        let span = (in.shape.zw - in.shape.xy) / size;
        let texel = textureSampleGrad(image_tex, image_smp, uv, vec2<f32>(span.x, 0.0), vec2<f32>(0.0, span.y));
        return texel * (in.color.a * rounded_cover(in.px, in.rect, in.params.x));
    }
    var coverage: f32;
    if in.params.z > 2.5 {
        // A segment with round caps: by the distance to it.
        let a = in.shape.xy;
        let ab = in.shape.zw - a;
        let t = clamp(dot(in.px - a, ab) / max(dot(ab, ab), 1e-6), 0.0, 1.0);
        let d = length(in.px - (a + ab * t));
        coverage = clamp(in.params.x + 0.5 - d, 0.0, 1.0);
    } else if in.params.z > 1.5 {
        coverage = clamp(box_shadow(in.shape.xy, in.shape.zw, in.px, max(in.params.y, 0.5), in.params.x), 0.0, 1.0);
    } else if in.params.z > 0.5 {
        var uv = in.uv;
        if in.params.w != 0.0 {
            // Turned about its centre: sample where this pixel was before the turn.
            let size = in.rect.zw - in.rect.xy;
            let d = in.px - (in.rect.xy + in.rect.zw) * 0.5;
            let c = cos(in.params.w);
            let s = sin(in.params.w);
            let t = (vec2<f32>(d.x * c + d.y * s, -d.x * s + d.y * c) + size * 0.5) / size;
            if any(t < vec2<f32>(0.0, 0.0)) || any(t > vec2<f32>(1.0, 1.0)) {
                discard;
            }
            uv = mix(in.shape.xy, in.shape.zw, t) / pc.atlas_size;
        }
        coverage = textureSampleLevel(atlas_tex, atlas_smp, uv, 0.0).r;
    } else {
        let half = (in.rect.zw - in.rect.xy) * 0.5;
        let center = (in.rect.xy + in.rect.zw) * 0.5;
        var radius = in.params.x;
        if in.params.w > 0.5 {
            // A radius per corner: the one of the corner this pixel is in.
            let rel = in.px - center;
            let top = select(in.shape.x, in.shape.y, rel.x >= 0.0);
            let bottom = select(in.shape.w, in.shape.z, rel.x >= 0.0);
            radius = select(bottom, top, rel.y < 0.0);
        }
        let r = min(radius, min(half.x, half.y));
        let q = abs(in.px - center) - half + vec2<f32>(r, r);
        let d = length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
        coverage = clamp(0.5 - d, 0.0, 1.0);
        let border = in.params.y;
        if border > 0.0 {
            coverage = coverage - clamp(0.5 - (d + border), 0.0, 1.0);
        }
    }
    let a = in.color.a * coverage;
    return vec4<f32>(in.color.rgb * a, a);
}
