// Instanced PS Vita Water-Drop Touch / Hover / Launch Ripple Rings (1 draw call)

struct RippleInstance {
    rect_px: vec4<f32>,   // x, y (top-left), w, h in logical points
    alpha: f32,
    progress: f32,
    intensity: f32,
    _pad0: f32,
};

@group(0) @binding(1)
var<storage, read> instances: array<RippleInstance>;

struct RippleOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) alpha: f32,
    @location(2) @interpolate(flat) progress: f32,
    @location(3) @interpolate(flat) intensity: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> RippleOut {
    let inst = instances[iid];
    let uv = quad_uv(vid);
    let px = inst.rect_px.xy + uv * inst.rect_px.zw;
    var out: RippleOut;
    out.position = vec4<f32>(screen_ndc(px), 0.990, 1.0);
    out.uv = uv;
    out.alpha = inst.alpha;
    out.progress = inst.progress;
    out.intensity = inst.intensity;
    return out;
}

@fragment
fn fs_main(in: RippleOut) -> @location(0) vec4<f32> {
    if (in.alpha <= 0.001) {
        discard;
    }

    let p = in.uv * 2.0 - vec2<f32>(1.0);
    let d = length(p);
    if (d > 1.0) {
        discard;
    }

    let progress = clamp(in.progress, 0.0, 1.0);
    let ring_r = 0.86;
    let thickness = mix(0.09, 0.035, progress);
    let outer_d = (d - ring_r) / thickness;
    let outer_ring = exp(-(outer_d * outer_d));
    let inner_d = (d - (ring_r - 0.16)) / (thickness * 1.4);
    let inner_echo = exp(-(inner_d * inner_d)) * 0.38;
    let soft_fill = (1.0 - smoothstep(ring_r - 0.28, ring_r, d)) * (1.0 - progress) * 0.12;

    let fade = pow(max(0.0, 1.0 - progress), 1.65) * smoothstep(0.0, 0.08, progress);
    let a = clamp((outer_ring * 0.78 + inner_echo + soft_fill) * fade * in.intensity * in.alpha, 0.0, 0.85);

    let col = vec3<f32>(0.90, 0.97, 1.0);
    let out_rgb = select(col, srgb_to_linear(col), scene.target_is_srgb > 0.5);
    return vec4<f32>(out_rgb * a, a);
}
