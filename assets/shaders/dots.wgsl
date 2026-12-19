// Instanced Left-Edge PS Vita Glowing Page Indicator Dots (1 draw call)

struct SceneUniforms {
    viewport_size: vec2<f32>,
    gyro_offset: vec2<f32>,
    gyro_strength: f32,
    coin_thickness: f32,
    lens_refraction: f32,
    specular_intensity: f32,
    specular_size: f32,
    rim_fresnel_glow: f32,
    bottom_bounce_glow: f32,
    back_frost_opacity: f32,
    icon_crop_zoom: f32,
    icon_vibrancy: f32,
    target_is_srgb: f32,
    _pad0: f32,
};

struct DotInstance {
    rect_px: vec4<f32>,   // x, y (top-left), w, h
    alpha: f32,
    active_weight: f32,
    _pad0: f32,
    _pad1: f32,
};

@group(0) @binding(0)
var<uniform> scene: SceneUniforms;

@group(0) @binding(1)
var<storage, read> instances: array<DotInstance>;

struct DotOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) alpha: f32,
    @location(2) @interpolate(flat) active_weight: f32,
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped / 12.92;
    let high = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(low, high, clamped > vec3<f32>(0.04045));
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> DotOut {
    var quad = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 1.0),
    );
    let inst = instances[iid];
    let uv = quad[vid];
    let px = inst.rect_px.xy + uv * inst.rect_px.zw;
    let vp = max(scene.viewport_size, vec2<f32>(1.0));
    let ndc = vec2<f32>(
        (px.x / vp.x) * 2.0 - 1.0,
        1.0 - (px.y / vp.y) * 2.0,
    );

    var out: DotOut;
    out.position = vec4<f32>(ndc, 0.02, 1.0);
    out.uv = uv;
    out.alpha = inst.alpha;
    out.active_weight = inst.active_weight;
    return out;
}

@fragment
fn fs_main(in: DotOut) -> @location(0) vec4<f32> {
    if (in.alpha <= 0.001) {
        discard;
    }

    let p = in.uv * 2.0 - vec2<f32>(1.0);
    let d = length(p);
    let active_w = clamp(in.active_weight, 0.0, 1.0);

    let core_r = 0.33;
    let ring_stroke = 1.0 - smoothstep(0.025, 0.095, abs(d - core_r));
    let inner_tint = (1.0 - smoothstep(core_r - 0.06, core_r, d)) * 0.16;
    let inactive_alpha = clamp(ring_stroke * 0.62 + inner_tint, 0.0, 0.72);
    let inactive_col = vec3<f32>(0.86, 0.93, 1.0);

    let solid_core = 1.0 - smoothstep(core_r - 0.03, core_r + 0.07, d);
    let bd = d / 0.56;
    let bloom = exp(-(bd * bd)) * 0.75;
    let active_alpha = clamp(solid_core + bloom * 0.78, 0.0, 1.0);
    let active_col = vec3<f32>(1.0, 1.0, 1.0);

    let out_a = mix(inactive_alpha, active_alpha, active_w) * in.alpha;
    let col = mix(inactive_col, active_col, active_w);
    let out_rgb = select(col, srgb_to_linear(col), scene.target_is_srgb > 0.5);

    return vec4<f32>(out_rgb * out_a, out_a);
}
