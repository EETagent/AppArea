// Sony PS Vita LiveArea Silk Wave Backdrop + Drifting Bokeh Light Motes
// Each pair of vertices shares a horizontal sample. The rasterizer interpolates between samples.

struct WaveUniforms {
    viewport_size: vec2f,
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
    gyro_offset: vec2f,
    motes_intensity: f32,
    gyro_strength: f32,
    top_color: vec4f,
    mid_color: vec4f,
    glow_color: vec4f,
    bottom_color: vec4f,
    ribbon_tint: vec4f,
};

@group(0) @binding(0)
var<uniform> u: WaveUniforms;

override WAVE_SEGMENTS: f32 = 128.0;

struct WaveOut {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) height: vec4f,
    @location(2) glint: vec4f,
    @location(3) horizon: vec2f,
    @location(4) phase: vec4f,
    @location(5) @interpolate(flat) drift: vec4f,
};

fn mote_drift(t: f32, phase: f32, depth: f32) -> vec2f {
    let gyro = u.gyro_offset * u.gyro_strength;
    let scroll = u.scroll_offset * u.scroll_parallax;
    return vec2f(sin(t * 0.14 + phase) * 0.35 + gyro.x * 0.16 * depth,
                 gyro.y * 0.12 * depth - (t * (0.14 / depth) + scroll * (0.45 * depth)));
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> WaveOut {
    const PHASE = vec4f(0.4, 2.1, 4.2, 5.5);
    const FREQ = vec4f(3.1, 2.5, 3.8, 2.1);
    const SPEED = vec4f(0.26, -0.21, 0.19, -0.16);
    let uv = vec2f(f32(vid >> 1u) / WAVE_SEGMENTS, f32(vid & 1u));
    let t = u.time * u.wave_speed;
    let x = uv.x + u.gyro_offset.x * 0.032 * u.gyro_strength;
    let amp = u.wave_amplitude * vec4f(1.0, 1.12, 0.94, 0.85);
    let height = vec4f(0.435, 0.370, 0.305, 0.245)
        + sin(x * FREQ + t * SPEED + PHASE) * (0.048 * amp)
        + sin(x * vec4f(5.4, 4.7, 6.2, 3.9) - t * vec4f(0.17, 0.14, -0.15, 0.12) + PHASE * 1.7) * (0.026 * amp)
        + cos(x * (FREQ * 0.55) + t * (SPEED * 0.6) + PHASE * 0.6) * (0.018 * amp);
    let glint = 0.65 + 0.35 * sin(x * 3.2 + t * 0.5 + PHASE);
    let phase = x * (FREQ * 1.35) + t * (SPEED * 0.85) + PHASE;
    let center = 0.30 + 0.032 * sin(x * 2.2 - t * 0.18);
    let bloom_d = (uv.x - (0.26 - u.gyro_offset.x * 0.08 * u.gyro_strength)) / 0.44;
    let bloom = 0.84 + 0.30 * exp(-bloom_d * bloom_d);
    let drift = vec4f(mote_drift(t, 0.0, 1.0), mote_drift(t, 2.1, 1.65));
    return WaveOut(vec4f(uv * 2.0 - 1.0, 0.999, 1.0), uv, height, glint, vec2f(center, bloom), phase, drift);
}

fn grade(col: vec3f) -> vec3f {
    if (u.hue_shift_rad == 0.0 && u.saturation == 1.0 && u.brightness == 1.0) {
        return saturate(col);
    }
    let k = vec3f(0.57735027);
    let c = cos(u.hue_shift_rad);
    let rotated = col * c + cross(k, col) * sin(u.hue_shift_rad) + k * dot(k, col) * (1.0 - c);
    let luma = dot(rotated, vec3f(0.2126, 0.7152, 0.0722));
    return saturate(mix(vec3f(luma), rotated, u.saturation) * u.brightness);
}

fn hash_seed(p: vec3f) -> vec3f {
    let v = fract(p);
    return v + dot(v, v.yzx + 33.33);
}

fn ribbons(d: vec4f, glint: vec4f, phase: vec4f) -> vec2f {
    // Above the mist only an edge tail below exp(-25) remains.
    if (all(d <= vec4f(-0.18))) { return vec2f(0.0); }
    // Below each crest only the body decays. Above it only the mist decays.
    let decay = exp(min(-d * vec4f(5.4, 4.6, 6.1, 7.0), d * 14.5));
    let fold = 0.74 + 0.26 * sin(phase + d * 5.2);
    let below = d > vec4f(0.0);
    let body = smoothstep(vec4f(-0.025), vec4f(0.012), d) * select(vec4f(1.0), decay, below) * fold;
    let mist = select(decay, vec4f(1.0), below) * (1.0 - smoothstep(vec4f(-0.01), vec4f(0.18), -d)) * 0.26;
    let edge = exp(-abs(d) * 140.0) * glint;
    return vec2f(dot(body + mist, vec4f(0.32, 0.36, 0.26, 0.18)),
                 dot(edge, vec4f(0.24, 0.26, 0.19, 0.13)));
}

fn mote(p: vec2f, cell_offset: f32, radius_scale: f32, t: f32) -> f32 {
    let cell = floor(p) + vec2f(cell_offset, 19.0);
    let seed = hash_seed(cell.xyx * vec3f(0.1031, 0.1030, 0.0973));
    let rnd = fract((seed.xx + seed.yz) * seed.zy);
    if (rnd.x <= 0.62) { return 0.0; }

    let jitter = (rnd - 0.5) * 0.62 + 0.08 * vec2f(
        sin(t * (0.5 + rnd.y) + rnd.x * 20.0),
        cos(t * (0.4 + rnd.x) + rnd.y * 20.0));
    let d = length(fract(p) - 0.5 - jitter);
    let radius = mix(0.032, 0.095, rnd.y) * radius_scale;
    let twinkle = 0.55 + 0.45 * sin(t * (1.2 + rnd.x * 2.4) + rnd.y * 31.4);
    let bd = d / (radius * 1.4);
    let bokeh = (1.0 - smoothstep(radius * 0.25, radius, d)) * 0.55 + exp(-bd * bd) * 0.45;
    return bokeh * twinkle;
}

@fragment
fn fs_main(in: WaveOut) -> @location(0) vec4f {
    let uv = in.uv;
    let t = u.time * u.wave_speed;

    let gyro_y = u.gyro_offset.y * 0.024 * u.gyro_strength;
    let parallax = clamp(u.scroll_offset * 0.032 * u.scroll_parallax, -0.20, 0.20);
    let y = uv.y + parallax - gyro_y;

    // 1. Multi-stop Sony LiveArea sky-to-ocean vertical gradient
    var base_col: vec3f;
    if (y > 0.44) {
        let k = smoothstep(0.44, 0.98, y);
        base_col = mix(u.mid_color.rgb, u.top_color.rgb, pow(k, 0.85));
    } else if (y > 0.22) {
        let k = smoothstep(0.22, 0.44, y);
        base_col = mix(u.glow_color.rgb * 0.86, u.mid_color.rgb, pow(k, 1.05));
    } else {
        let k = smoothstep(0.0, 0.22, y);
        base_col = mix(u.bottom_color.rgb, u.glow_color.rgb * 0.86, pow(k, 0.92));
    }

    // Broad luminous horizon atmospheric band
    let horizon_d = (y - in.horizon.x) / 0.155;
    let horizon_band = exp(-horizon_d * horizon_d);
    let horizon_mix = saturate(horizon_band * 0.68 * in.horizon.y * u.wave_glow);
    base_col = mix(base_col, u.glow_color.rgb, horizon_mix);

    // 2. Four intersecting silk wave ribbons
    let silk = ribbons(in.height - y, in.glint, in.phase);
    let veil = clamp(silk.x * 0.64 * u.wave_glow, 0.0, 0.78);
    var col = mix(base_col, u.ribbon_tint.rgb, veil);
    col += u.ribbon_tint.rgb * (silk.y * 0.45 * u.wave_glow);

    // 3. Floating bokeh sparkle motes
    if (u.motes_intensity > 0.01 && uv.y > 0.02 && uv.y < 0.95) {
        let aspect = u.viewport_size.x / max(1.0, u.viewport_size.y);
        let p = vec2f(uv.x * aspect, uv.y);
        let near = mote(p * 6.5 + in.drift.xy, 0.0, 1.15, t);
        let far = mote(p * 10.5 + in.drift.zw, 37.0, 0.78, t);
        let mask = smoothstep(0.02, 0.25, uv.y) * (1.0 - smoothstep(0.32, 0.95, uv.y));
        col += u.ribbon_tint.rgb * ((near * 0.20 + far * 0.12) * mask * u.motes_intensity);
    }

    // Subtle deep-corner vignetting
    let corner_d = vec2f((uv.x - 0.5) * 1.15, max(0.0, uv.y - 0.48) * 1.55);
    let vig = 1.0 - clamp(dot(corner_d, corner_d) * 0.30, 0.0, 0.32);
    col *= vig;

    let seed = hash_seed(in.position.xyx * 0.1031);
    let dither = (fract((seed.x + seed.y) * seed.z) - 0.5) / 255.0;
    return output_color(saturate(grade(col) + dither), u.bg_alpha);
}
