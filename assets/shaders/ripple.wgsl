// Instanced PS Vita Water-Drop Touch / Hover / Launch Ripple Rings (1 draw call)

struct RippleInstance {
    rect_px: vec4f,   // x, y (top-left), w, h in logical points
    alpha: f32,
    progress: f32,
    intensity: f32,
    _pad0: f32,
};

@group(0) @binding(1)
var<storage, read> instances: array<RippleInstance>;

struct RippleOut {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) progress: f32,
    @location(2) @interpolate(flat) opacity: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> RippleOut {
    let inst = instances[iid];
    let uv = quad_uv(vid);
    let px = inst.rect_px.xy + uv * inst.rect_px.zw;
    let progress = saturate(inst.progress);
    let fade = pow(1.0 - progress, 1.65) * smoothstep(0.0, 0.08, progress);
    return RippleOut(vec4f(screen_ndc(px), 0.990, 1.0), uv, progress, fade * inst.intensity * inst.alpha);
}

@fragment
fn fs_main(in: RippleOut) -> @location(0) vec4f {
    let p = in.uv * 2.0 - vec2f(1.0);
    let d = length(p);
    if (d > 1.0) {
        discard;
    }

    let ring_r = 0.86;
    let thickness = mix(0.09, 0.035, in.progress);
    let outer_d = (d - ring_r) / thickness;
    let outer_ring = gaussian(outer_d);
    let inner_d = (d - (ring_r - 0.16)) / (thickness * 1.4);
    let inner_echo = gaussian(inner_d) * 0.38;
    let soft_fill = (1.0 - smoothstep(ring_r - 0.28, ring_r, d)) * (1.0 - in.progress) * 0.12;

    let a = clamp((outer_ring * 0.78 + inner_echo + soft_fill) * in.opacity, 0.0, 0.85);

    let col = vec3f(0.90, 0.97, 1.0);
    return output_color(col, a);
}
