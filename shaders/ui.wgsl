// One pipeline for everything zax draws: each instance is a quad, either a rounded rectangle
// (filled or a border) worked out by its signed distance, or a glyph sampled from the atlas.
// Positions are physical pixels; colors are straight RGBA, premultiplied here.

struct Push {
    viewport: vec2<f32>,
    atlas_size: vec2<f32>,
}

var<immediate> pc: Push;

@group(0) @binding(0) var atlas_tex: texture_2d<f32>;
@group(0) @binding(1) var atlas_smp: sampler;

struct Inst {
    @location(0) rect: vec4<f32>,   // x0, y0, x1, y1
    @location(1) color: vec4<f32>,
    @location(2) uv: vec4<f32>,     // atlas pixels: x0, y0, x1, y1
    @location(3) params: vec4<f32>, // radius, border width (0: filled), kind (0 rect, 1 glyph), unused
    @location(4) clip: vec4<f32>,   // x0, y0, x1, y1: only this part is drawn
}

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) px: vec2<f32>,
    @location(1) @interpolate(flat) rect: vec4<f32>,
    @location(2) @interpolate(flat) color: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) @interpolate(flat) params: vec4<f32>,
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
    return out;
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4<f32> {
    var coverage: f32;
    if in.params.z > 0.5 {
        coverage = textureSampleLevel(atlas_tex, atlas_smp, in.uv, 0.0).r;
    } else {
        let half = (in.rect.zw - in.rect.xy) * 0.5;
        let center = (in.rect.xy + in.rect.zw) * 0.5;
        let r = min(in.params.x, min(half.x, half.y));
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
