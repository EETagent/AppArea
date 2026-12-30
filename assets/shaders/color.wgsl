// Both are fixed when the pipeline is created. Display P3 shares sRGB's transfer curve.
override TARGET_IS_SRGB: bool = true;
override TARGET_IS_P3: bool = false;

fn srgb_to_linear(c: vec3f) -> vec3f {
    let clamped = saturate(c);
    let low = clamped / 12.92;
    let high = pow((clamped + vec3f(0.055)) / 1.055, vec3f(2.4));
    return select(low, high, clamped > vec3f(0.04045));
}

fn target_linear(rgb: vec3f) -> vec3f {
    // Linear sRGB -> Display P3 (D65), column-major. See renderer/color.rs.
    const TO_P3 = mat3x3f(
        vec3f(0.822462, 0.0331942, 0.01708263),
        vec3f(0.177538, 0.9668058, 0.07239744),
        vec3f(0.0, 0.0, 0.91051996),
    );
    return select(rgb, TO_P3 * rgb, TARGET_IS_P3);
}

fn target_rgb(rgb: vec3f) -> vec3f {
    if (!TARGET_IS_SRGB) { return rgb; }
    return target_linear(srgb_to_linear(rgb));
}

fn output_color(rgb: vec3f, alpha: f32) -> vec4f {
    return vec4f(target_rgb(rgb) * alpha, alpha);
}
