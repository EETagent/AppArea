// Shared by every instanced launcher pipeline. Match SceneUniforms in Rust.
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
    _pad: vec2<f32>,
    theme_tint: vec4<f32>,
    theme_deep: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> scene: SceneUniforms;

fn gaussian(x: f32) -> f32 {
    return exp(-x * x);
}

fn quad_uv(vid: u32) -> vec2<f32> {
    return vec2<f32>(f32(vid & 1u), f32(vid >> 1u));
}

fn screen_ndc(px: vec2<f32>) -> vec2<f32> {
    let vp = max(scene.viewport_size, vec2<f32>(1.0));
    return vec2<f32>(
        (px.x / vp.x) * 2.0 - 1.0,
        1.0 - (px.y / vp.y) * 2.0,
    );
}
