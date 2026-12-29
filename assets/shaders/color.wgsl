// Both are fixed when the pipeline is created. Display P3 shares sRGB's transfer curve.
override TARGET_IS_SRGB: bool = true;
override TARGET_IS_P3: bool = false;

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped / 12.92;
    let high = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(low, high, clamped > vec3<f32>(0.04045));
}

fn target_linear(rgb: vec3<f32>) -> vec3<f32> {
    // Linear sRGB -> Display P3 (D65), column-major. See renderer/color.rs.
    const TO_P3 = mat3x3<f32>(
        vec3<f32>(0.822462, 0.0331942, 0.01708263),
        vec3<f32>(0.177538, 0.9668058, 0.07239744),
        vec3<f32>(0.0, 0.0, 0.91051996),
    );
    return select(rgb, TO_P3 * rgb, TARGET_IS_P3);
}

fn target_rgb(rgb: vec3<f32>) -> vec3<f32> {
    if (!TARGET_IS_SRGB) { return rgb; }
    return target_linear(srgb_to_linear(rgb));
}

fn output_color(rgb: vec3<f32>, alpha: f32) -> vec4<f32> {
    return vec4<f32>(target_rgb(rgb) * alpha, alpha);
}
