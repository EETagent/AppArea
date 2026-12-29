// The attachment format is fixed when the pipeline is created.
override TARGET_IS_SRGB: bool = true;

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped / 12.92;
    let high = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(low, high, clamped > vec3<f32>(0.04045));
}

fn output_color(rgb: vec3<f32>, alpha: f32) -> vec4<f32> {
    let c = select(rgb, srgb_to_linear(rgb), TARGET_IS_SRGB);
    return vec4<f32>(c * alpha, alpha);
}
