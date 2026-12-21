// Instanced True 3D Beveled Lenticular Glass Orbs (1 draw call on procedural coin mesh)
// Samples zero-bleed mipmapped `texture_2d_array<f32>` (Rgba8UnormSrgb).

struct CoinInstance {
    transform: CoinTransform,
    is_echo_shell: f32,
    icon_layer: u32,
};

@group(0) @binding(1)
var<storage, read> instances: array<CoinInstance>;

struct BubbleOut {
    @builtin(position) position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) local_pos: vec3<f32>,
    @location(2) @interpolate(flat) part_id: f32,
    @location(3) view_dir: vec3<f32>,
    @location(4) @interpolate(flat) alpha: f32,
    @location(5) @interpolate(flat) hover_glow: f32,
    @location(6) @interpolate(flat) rot_xy: vec2<f32>,
    @location(7) @interpolate(flat) is_echo_shell: f32,
    @location(8) @interpolate(flat) focus_ring: f32,
    @location(9) @interpolate(flat) icon_layer: u32,
};

@vertex
fn vs_main(v: BubbleVertex, @builtin(instance_index) iid: u32) -> BubbleOut {
    let inst = instances[iid].transform;

    let projected = project_coin(v, inst);
    var out: BubbleOut;
    out.position = projected.position;
    out.world_normal = projected.world_normal;
    out.local_pos = v.position;
    out.part_id = v.part_id;
    out.view_dir = projected.view_dir;
    out.alpha = inst.alpha;
    out.hover_glow = inst.hover_glow;
    out.rot_xy = vec2<f32>(inst.rot_x, inst.rot_y);
    out.is_echo_shell = instances[iid].is_echo_shell;
    out.focus_ring = inst.focus_ring;
    out.icon_layer = instances[iid].icon_layer;
    return out;
}

fn shade_bubble(in: BubbleOut, burst: bool) -> vec4<f32> {
    // Invisible instances (`alpha <= 0.001`) are culled on CPU so Early-Z remains enabled.
    let n = normalize(in.world_normal);
    let v = normalize(in.view_dir);
    let ndotv = clamp(dot(n, v), 0.0, 1.0);
    let fresnel = pow(1.0 - ndotv, 2.8);

    let light_drift = scene.gyro_offset * (0.28 * scene.gyro_strength);
    let key_dir = normalize(vec3<f32>(-0.28 + light_drift.x, 0.68 - light_drift.y * 0.75, 0.92));
    let rim_light_dir = normalize(vec3<f32>(0.35 - light_drift.x * 0.6, -0.78 + light_drift.y * 0.5, 0.52));

    let p = in.local_pos.xy;
    let r = length(p);
    let layer = i32(in.icon_layer);

    let is_rim = (in.part_id > 0.45 && in.part_id < 1.55);
    let is_back = (in.part_id >= 1.55);

    // Compute smooth continuous dome UVs and screen-space gradients before selecting dome/back/rim
    // so 2x2 fragment quads straddling part seams never suffer a mip-level discontinuity spike.
    let zoom = max(0.65, scene.icon_crop_zoom);
    let r2 = dot(p, p);
    let refract_scale = mix(1.0, 0.90 + 0.22 * r2, scene.lens_refraction);
    let warped_front = p * refract_scale;
    let front_uv = clamp(
        vec2<f32>(0.5 + (warped_front.x * 0.5) / zoom, 0.5 - (warped_front.y * 0.5) / zoom),
        vec2<f32>(0.002),
        vec2<f32>(0.998),
    );
    let d_front_dx = dpdx(front_uv);
    let d_front_dy = dpdy(front_uv);

    let back_uv = vec2<f32>(1.0 - front_uv.x, front_uv.y);
    let d_back_dx = vec2<f32>(-d_front_dx.x, d_front_dx.y);
    let d_back_dy = vec2<f32>(-d_front_dy.x, d_front_dy.y);

    let dome_uv = select(front_uv, back_uv, is_back);
    let dome_dx = select(d_front_dx, d_back_dx, is_back);
    let dome_dy = select(d_front_dy, d_back_dy, is_back);

    let edge_dir = select(vec2<f32>(1.0, 0.0), p / max(0.0001, r), r > 0.0001);
    let edge_uv = vec2<f32>(0.5 + edge_dir.x * 0.36, 0.5 - edge_dir.y * 0.36);

    let sample_uv = select(dome_uv, edge_uv, is_rim);
    let sample_dx = select(dome_dx, vec2<f32>(0.016, 0.0), is_rim);
    let sample_dy = select(dome_dy, vec2<f32>(0.0, 0.016), is_rim);

    // Hardware samples Rgba8UnormSrgb in linear space; convert to perceptual sRGB for 1:1 VitaBoard optics
    let sampled_lin = textureSampleGrad(icon_array, icon_sampler, sample_uv, layer, sample_dx, sample_dy).rgb;
    let sampled_srgb = linear_to_srgb(sampled_lin);

    var final_rgb: vec3<f32>;

    if (is_rim) {
        let glass_base = mix(sampled_srgb, vec3<f32>(0.86, 0.91, 0.97), 0.68);
        let diff = 0.62 + 0.38 * max(0.0, dot(n, key_dir));
        let bevel_ridge = 0.78 + 0.22 * cos(in.local_pos.z * 28.0);
        let rim_sheen = fresnel * 0.38 * scene.rim_fresnel_glow;
        var highlight = rim_sheen * 0.45;
        if (!burst) {
            let h_vec = normalize(key_dir + v);
            let spec = pow(max(0.0, dot(n, h_vec)), 32.0) * 1.05 * scene.specular_intensity;
            highlight = spec + rim_sheen;
        }
        final_rgb = glass_base * diff * bevel_ridge + vec3<f32>(0.96, 0.99, 1.0) * highlight;
    } else {
        var icon_col = sampled_srgb;
        let luma = dot(icon_col, vec3<f32>(0.2126, 0.7152, 0.0722));
        icon_col = clamp(
            mix(vec3<f32>(luma), icon_col, scene.icon_vibrancy + in.hover_glow * 0.08),
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );

        if (is_back) {
            let milky_glass = vec3<f32>(0.88, 0.92, 0.96);
            let frost = clamp(scene.back_frost_opacity + 0.14 * r * r, 0.15, 0.96);
            icon_col = mix(icon_col, milky_glass, frost);
        }

        let sphere_light = 0.85 + 0.19 * max(0.0, dot(n, key_dir)) + in.hover_glow * 0.04;
        let top_to_bot = 1.0 + 0.045 * p.y;
        let rim_ao = 1.0 - 0.27 * pow(clamp(r, 0.0, 1.0), 2.45);
        let shaded = icon_col * sphere_light * top_to_bot * rim_ao;

        let spec_sz = max(0.35, scene.specular_size);
        let dome_spec_center = vec2<f32>(
            -0.08 + light_drift.x * 0.42 + in.rot_xy.y * 0.35,
             0.50 - light_drift.y * 0.26 - in.rot_xy.x * 0.35,
        );
        let d_spec = (p - dome_spec_center) / vec2<f32>(0.58 * spec_sz, 0.33 * spec_sz);
        let dome_glow = exp(-dot(d_spec, d_spec) * 1.85) * (1.0 - smoothstep(0.54, 0.98, r));
        let spec_mask = mix(1.0, 0.45, in.is_echo_shell);
        if (burst) {
            let glass_highlight = vec3<f32>(1.0) * (dome_glow * 0.48 * scene.specular_intensity) * spec_mask;
            let rim_catch = smoothstep(0.76, 0.99, r) * (0.15 + 0.34 * fresnel) * scene.rim_fresnel_glow;
            let glass_rim = vec3<f32>(0.92, 0.97, 1.0) * rim_catch * spec_mask;

            final_rgb = shaded + (vec3<f32>(1.0) - shaded * 0.48) * glass_highlight + glass_rim;
        } else {
            let upper_arc = smoothstep(0.14, 0.78, p.y)
                * (1.0 - smoothstep(0.70, 0.99, r))
                * (1.0 - smoothstep(0.0, 0.58, abs(p.x - light_drift.x * 0.25) * 0.88));
            let hover_spec_boost = 1.0 + in.hover_glow * 0.24;
            let dome_crescent = (dome_glow * 0.48 + upper_arc * 0.20) * scene.specular_intensity * hover_spec_boost;

            let h_vec = normalize(key_dir + v);
            let clearcoat = pow(max(0.0, dot(n, h_vec)), 42.0 / spec_sz) * 0.48 * scene.specular_intensity * hover_spec_boost;

            let lower_arc = (1.0 - smoothstep(-0.84, -0.14, p.y))
                * smoothstep(0.42, 0.93, r)
                * (1.0 - smoothstep(0.90, 1.01, r));
            let bottom_bounce = lower_arc * 0.42 * scene.bottom_bounce_glow * (1.0 + in.hover_glow * 0.20);
            let bounce_tint = mix(icon_col + vec3<f32>(0.30), vec3<f32>(0.88, 0.96, 1.0), 0.56);

            let rim_catch = smoothstep(0.76, 0.99, r) * (0.15 + 0.34 * fresnel + in.hover_glow * 0.40) * scene.rim_fresnel_glow;
            let back_rim_spec = pow(max(0.0, dot(n, normalize(rim_light_dir + v))), 18.0) * 0.16 * scene.bottom_bounce_glow;

            let glass_highlight = vec3<f32>(1.0) * (dome_crescent + clearcoat) * spec_mask;
            let glass_bounce = bounce_tint * (bottom_bounce + back_rim_spec) * spec_mask;
            let glass_rim = vec3<f32>(0.92, 0.97, 1.0) * rim_catch * spec_mask;

            final_rgb = shaded + (vec3<f32>(1.0) - shaded * 0.48) * glass_highlight + glass_bounce + glass_rim;

            // Crisp subtle keyboard focus ring (auto-hidden on mouse/touch activity)
            if (in.focus_ring > 0.01) {
                let ring = smoothstep(0.84, 0.94, r) * (1.0 - smoothstep(0.95, 1.01, r));
                final_rgb = mix(final_rgb, vec3<f32>(0.94, 0.99, 1.0), ring * 0.85 * in.focus_ring);
            }
        }
    }

    final_rgb = clamp(final_rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let out_rgb = select(final_rgb, srgb_to_linear(final_rgb), scene.target_is_srgb > 0.5);
    return vec4<f32>(out_rgb * in.alpha, in.alpha);
}

// Separate entry points keep the lighter 15-shell shading a pipeline-time choice.
@fragment
fn fs_main(in: BubbleOut) -> @location(0) vec4<f32> {
    return shade_bubble(in, false);
}

@fragment
fn fs_burst(in: BubbleOut) -> @location(0) vec4<f32> {
    return shade_bubble(in, true);
}
