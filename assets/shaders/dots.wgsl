// Instanced Left-Edge PS Vita Glowing Page Indicator Dots (1 draw call)

struct DotInstance {
    rect_px: vec4f,   // x, y (top-left), w, h
    alpha: f32,
    active_weight: f32,
    _pad0: f32,
    _pad1: f32,
};

@group(0) @binding(1)
var<storage, read> instances: array<DotInstance>;

struct DotOut {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) alpha: f32,
    @location(2) @interpolate(flat) active_weight: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> DotOut {
    let inst = instances[iid];
    let uv = quad_uv(vid);
    let px = inst.rect_px.xy + uv * inst.rect_px.zw;
    return DotOut(vec4f(screen_ndc(px), 0.02, 1.0), uv, inst.alpha, saturate(inst.active_weight));
}

@fragment
fn fs_main(in: DotOut) -> @location(0) vec4f {
    let p = in.uv * 2.0 - vec2f(1.0);
    let d = length(p);

    let core_r = 0.33;
    let ring_stroke = 1.0 - smoothstep(0.025, 0.095, abs(d - core_r));
    let inner_tint = (1.0 - smoothstep(core_r - 0.06, core_r, d)) * 0.16;
    let inactive_alpha = clamp(ring_stroke * 0.62 + inner_tint, 0.0, 0.72);
    let inactive_col = vec3f(0.86, 0.93, 1.0);

    let solid_core = 1.0 - smoothstep(core_r - 0.03, core_r + 0.07, d);
    let bloom = gaussian(d / 0.56) * 0.75;
    let active_alpha = saturate(solid_core + bloom * 0.78);
    let active_col = vec3f(1.0, 1.0, 1.0);

    let out_a = mix(inactive_alpha, active_alpha, in.active_weight) * in.alpha;
    let col = mix(inactive_col, active_col, in.active_weight);
    return output_color(col, out_a);
}
