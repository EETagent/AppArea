// Sony PS Vita LiveArea Silk Wave Backdrop + Drifting Bokeh Light Motes
// Single fullscreen triangle draw call inside the 4x MSAA + Depth32Float RenderPass.

struct WaveUniforms {
    viewport_size: vec2<f32>,
    time: f32,
    scroll_offset: f32,
    bg_alpha: f32,
    hue_shift_rad: f32,
    saturation: f32,
    brightness: f32,
    wave_speed: f32,
    wave_amplitude: f32,
    wave_glow: f32,
    scroll_parallax: f32,
    gyro_offset: vec2<f32>,
    motes_intensity: f32,
    gyro_strength: f32,
    top_color: vec4<f32>,
    mid_color: vec4<f32>,
    glow_color: vec4<f32>,
    bottom_color: vec4<f32>,
    ribbon_tint: vec4<f32>,
    target_is_srgb: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
};

@group(0) @binding(0)
var<uniform> u: WaveUniforms;

struct FullscreenOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> FullscreenOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 3.0, -1.0),
        vec2<f32>(-1.0,  3.0)
    );
    let p = pos[vid];
    var out: FullscreenOut;
    out.position = vec4<f32>(p, 0.999, 1.0);
    out.uv = p * 0.5 + vec2<f32>(0.5, 0.5);
    return out;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped / 12.92;
    let high = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(low, high, clamped > vec3<f32>(0.04045));
}

fn apply_hue_sat_bright(col: vec3<f32>, hue_rad: f32, sat: f32, bright: f32) -> vec3<f32> {
    let k = vec3<f32>(0.57735027);
    let cos_a = cos(hue_rad);
    let sin_a = sin(hue_rad);
    let rotated = col * cos_a + cross(k, col) * sin_a + k * dot(k, col) * (1.0 - cos_a);
    let luma = dot(rotated, vec3<f32>(0.2126, 0.7152, 0.0722));
    let saturated = mix(vec3<f32>(luma), rotated, sat);
    return clamp(saturated * bright, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += vec3<f32>(dot(p3, p3.yzx + vec3<f32>(33.33)));
    return fract((p3.x + p3.y) * p3.z);
}

fn hash22(p: vec2<f32>) -> vec2<f32> {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p3 += vec3<f32>(dot(p3, p3.yzx + vec3<f32>(33.33)));
    return fract((p3.xx + p3.yz) * p3.zy);
}

fn evaluate_silk_ribbon(
    x: f32,
    y: f32,
    t: f32,
    base_height: f32,
    freq_a: f32,
    freq_b: f32,
    speed_a: f32,
    speed_b: f32,
    amp: f32,
    drape_falloff: f32,
    phase_offset: f32,
) -> vec2<f32> {
    let h = base_height
        + sin(x * freq_a + t * speed_a + phase_offset) * (0.048 * amp)
        + sin(x * freq_b - t * speed_b + phase_offset * 1.7) * (0.026 * amp)
        + cos((x * (freq_a * 0.55) + t * (speed_a * 0.6)) + phase_offset * 0.6) * (0.018 * amp);

    let d_below = h - y;
    let fold_mod = 0.74 + 0.26 * sin(x * (freq_a * 1.35) + d_below * 5.2 + t * (speed_a * 0.85) + phase_offset);
    let body = smoothstep(-0.025, 0.012, d_below) * exp(-max(0.0, d_below) * drape_falloff) * fold_mod;
    let upper_mist = exp(-max(0.0, -d_below) * 14.5) * (1.0 - smoothstep(-0.01, 0.18, -d_below)) * 0.26;
    let edge_line = exp(-abs(d_below) * 140.0) * (0.65 + 0.35 * sin(x * 3.2 + t * 0.5 + phase_offset));

    return vec2<f32>(body + upper_mist, edge_line);
}

fn evaluate_floating_motes(uv: vec2<f32>, aspect: f32, t: f32, scroll_offset: f32, gyro: vec2<f32>) -> f32 {
    var accum = 0.0;

    for (var layer: i32 = 0; layer < 2; layer = layer + 1) {
        let depth = select(1.65, 1.0, layer == 0);
        let grid_scale = select(10.5, 6.5, layer == 0);
        var p = vec2<f32>(uv.x * aspect, uv.y) * grid_scale;
        p.x += sin(t * 0.14 + f32(layer) * 2.1) * 0.35 + gyro.x * 0.16 * depth;
        p.y -= t * (0.14 / depth) + scroll_offset * (0.45 * depth) - gyro.y * 0.12 * depth;

        let cell = floor(p);
        let f = fract(p) - vec2<f32>(0.5);

        let rnd = hash22(cell + vec2<f32>(f32(layer) * 37.0, 19.0));
        if (rnd.x > 0.62) {
            var jitter = (rnd - vec2<f32>(0.5)) * 0.62;
            jitter.x += sin(t * (0.5 + rnd.y) + rnd.x * 20.0) * 0.08;
            jitter.y += cos(t * (0.4 + rnd.x) + rnd.y * 20.0) * 0.08;

            let d = length(f - jitter);
            let radius = mix(0.032, 0.095, rnd.y) * select(0.78, 1.15, layer == 0);
            let twinkle = 0.55 + 0.45 * sin(t * (1.2 + rnd.x * 2.4) + rnd.y * 31.4);

            let denom = max(0.015, radius * 1.4);
            let bd = d / denom;
            let bokeh = (1.0 - smoothstep(radius * 0.25, radius, d)) * 0.55 + exp(-(bd * bd)) * 0.45;
            accum += bokeh * twinkle * select(0.12, 0.20, layer == 0);
        }
    }

    let vertical_mask = smoothstep(0.02, 0.25, uv.y) * (1.0 - smoothstep(0.32, 0.95, uv.y));
    return accum * vertical_mask;
}

@fragment
fn fs_main(in: FullscreenOut) -> @location(0) vec4<f32> {
    if (u.bg_alpha <= 0.001) {
        return vec4<f32>(0.0, 0.0, 0.0, 0.0);
    }

    let uv = in.uv;
    let t = u.time * u.wave_speed;

    let gyro_x = u.gyro_offset.x * 0.032 * u.gyro_strength;
    let gyro_y = u.gyro_offset.y * 0.024 * u.gyro_strength;
    let parallax = clamp(u.scroll_offset * 0.032 * u.scroll_parallax, -0.20, 0.20);
    let y = uv.y + parallax - gyro_y;
    let x = uv.x + gyro_x;

    // 1. Multi-stop Sony LiveArea sky-to-ocean vertical gradient
    var base_col: vec3<f32>;
    if (y > 0.44) {
        let k = max(0.0, smoothstep(0.44, 0.98, y));
        base_col = mix(u.mid_color.rgb, u.top_color.rgb, pow(k, 0.85));
    } else if (y > 0.22) {
        let k = max(0.0, smoothstep(0.22, 0.44, y));
        base_col = mix(u.glow_color.rgb * 0.86, u.mid_color.rgb, pow(k, 1.05));
    } else {
        let k = max(0.0, smoothstep(0.0, 0.22, y));
        base_col = mix(u.bottom_color.rgb, u.glow_color.rgb * 0.86, pow(k, 0.92));
    }

    // Broad luminous horizon atmospheric band
    let horizon_center = 0.30 + 0.032 * sin(x * 2.2 - t * 0.18);
    let horizon_d = (y - horizon_center) / 0.155;
    let horizon_band = exp(-(horizon_d * horizon_d));
    let bloom_center_x = 0.26 - u.gyro_offset.x * 0.08 * u.gyro_strength;
    let bloom_d = (uv.x - bloom_center_x) / 0.44;
    let side_bloom = 0.84 + 0.30 * exp(-(bloom_d * bloom_d));
    let horizon_mix = clamp(horizon_band * 0.68 * side_bloom * u.wave_glow, 0.0, 1.0);
    base_col = mix(base_col, u.glow_color.rgb, horizon_mix);

    // 2. Four intersecting silk wave ribbons
    let amp = u.wave_amplitude;
    let r1 = evaluate_silk_ribbon(x, y, t, 0.435, 3.1, 5.4,  0.26,  0.17, amp,        5.4, 0.4);
    let r2 = evaluate_silk_ribbon(x, y, t, 0.370, 2.5, 4.7, -0.21,  0.14, amp * 1.12, 4.6, 2.1);
    let r3 = evaluate_silk_ribbon(x, y, t, 0.305, 3.8, 6.2,  0.19, -0.15, amp * 0.94, 6.1, 4.2);
    let r4 = evaluate_silk_ribbon(x, y, t, 0.245, 2.1, 3.9, -0.16,  0.12, amp * 0.85, 7.0, 5.5);

    let ribbon_body = r1.x * 0.32 + r2.x * 0.36 + r3.x * 0.26 + r4.x * 0.18;
    let ribbon_edges = r1.y * 0.24 + r2.y * 0.26 + r3.y * 0.19 + r4.y * 0.13;

    var col = base_col;
    let veil_factor = clamp(ribbon_body * 0.64 * u.wave_glow, 0.0, 0.78);
    col = mix(col, u.ribbon_tint.rgb, veil_factor);
    col += u.ribbon_tint.rgb * (ribbon_edges * 0.45 * u.wave_glow);

    // 3. Floating bokeh sparkle motes
    if (u.motes_intensity > 0.01) {
        let aspect = u.viewport_size.x / max(1.0, u.viewport_size.y);
        let motes = evaluate_floating_motes(
            uv,
            aspect,
            t,
            u.scroll_offset * u.scroll_parallax,
            u.gyro_offset * u.gyro_strength,
        );
        col += u.ribbon_tint.rgb * (motes * u.motes_intensity);
    }

    // Subtle deep-corner vignetting
    let corner_d = vec2<f32>((uv.x - 0.5) * 1.15, max(0.0, uv.y - 0.48) * 1.55);
    let vig = 1.0 - clamp(dot(corner_d, corner_d) * 0.30, 0.0, 0.32);
    col *= vig;

    col = apply_hue_sat_bright(col, u.hue_shift_rad, u.saturation, u.brightness);
    let dither = (hash12(in.position.xy) - 0.5) / 255.0;
    col = clamp(col + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));

    let out_rgb = select(col, srgb_to_linear(col), u.target_is_srgb > 0.5);
    return vec4<f32>(out_rgb * u.bg_alpha, u.bg_alpha);
}
