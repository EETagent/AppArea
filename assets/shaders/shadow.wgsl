// Instanced Analytical Soft Elliptical Drop Shadows (1 draw call)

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

struct ShadowInstance {
    center_px: vec2<f32>,
    radius_px: f32,
    opacity: f32,
    softness: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
};

@group(0) @binding(0)
var<uniform> scene: SceneUniforms;

@group(0) @binding(1)
var<storage, read> instances: array<ShadowInstance>;

struct ShadowOut {
    @builtin(position) position: vec4<f32>,
    @location(0) local_pos: vec2<f32>,
    @location(1) @interpolate(flat) opacity: f32,
    @location(2) @interpolate(flat) softness: f32,
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped / 12.92;
    let high = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(low, high, clamped > vec3<f32>(0.04045));
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> ShadowOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    let inst = instances[iid];
    let c = corners[vid];
    let quad_r = inst.radius_px * 2.25;
    let px = inst.center_px + c * quad_r;
    let vp = max(scene.viewport_size, vec2<f32>(1.0));
    let ndc = vec2<f32>(
        (px.x / vp.x) * 2.0 - 1.0,
        1.0 - (px.y / vp.y) * 2.0,
    );

    var out: ShadowOut;
    out.position = vec4<f32>(ndc, 0.985, 1.0);
    out.local_pos = c * 2.25;
    out.opacity = inst.opacity;
    out.softness = inst.softness;
    return out;
}

@fragment
fn fs_main(in: ShadowOut) -> @location(0) vec4<f32> {
    let r = length(in.local_pos);
    if (r > 2.20 || in.opacity <= 0.001) {
        discard;
    }

    let spread = max(0.35, in.softness);
    let core = exp(-pow(r / (0.64 * spread), 2.35));
    let penumbra = exp(-pow(r / (0.94 * spread), 2.05)) * 0.38;
    let window = 1.0 - smoothstep(1.15, 2.15, r);
    let a = clamp((core * 0.76 + penumbra) * window * in.opacity, 0.0, 0.90);

    let shadow_col = vec3<f32>(0.01, 0.025, 0.06);
    let out_rgb = select(shadow_col, srgb_to_linear(shadow_col), scene.target_is_srgb > 0.5);
    return vec4<f32>(out_rgb * a, a);
}
