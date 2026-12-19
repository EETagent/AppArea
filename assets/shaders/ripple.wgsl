// Instanced PS Vita Water-Drop Touch / Hover / Launch Ripple Rings (1 draw call)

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

struct RippleInstance {
    rect_px: vec4<f32>,   // x, y (top-left), w, h in logical points
    alpha: f32,
    progress: f32,
    intensity: f32,
    _pad0: f32,
};

@group(0) @binding(0)
var<uniform> scene: SceneUniforms;

@group(0) @binding(1)
var<storage, read> instances: array<RippleInstance>;

struct RippleOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) alpha: f32,
    @location(2) @interpolate(flat) progress: f32,
    @location(3) @interpolate(flat) intensity: f32,
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped / 12.92;
    let high = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(low, high, clamped > vec3<f32>(0.04045));
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> RippleOut {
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

    var out: RippleOut;
    out.position = vec4<f32>(ndc, 0.990, 1.0);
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
