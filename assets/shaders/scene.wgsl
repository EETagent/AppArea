// Shared by every instanced launcher pipeline. Match SceneUniforms in Rust.
struct SceneUniforms {
    viewport_size: vec2f,
    gyro_offset: vec2f,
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
    _pad: vec2f,
    theme_tint: vec4f,
    theme_deep: vec4f,
};

@group(0) @binding(0)
var<uniform> scene: SceneUniforms;

fn gaussian(x: f32) -> f32 {
    return exp(-x * x);
}

fn quad_uv(vid: u32) -> vec2f {
    return vec2f(f32(vid & 1u), f32(vid >> 1u));
}

fn screen_ndc(px: vec2f) -> vec2f {
    let vp = max(scene.viewport_size, vec2f(1.0));
    return vec2f(
        (px.x / vp.x) * 2.0 - 1.0,
        1.0 - (px.y / vp.y) * 2.0,
    );
}
