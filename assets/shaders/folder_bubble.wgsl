// Instanced True 3D Translucent Crystal PS Vita Folder Orbs (1 draw call on procedural coin mesh)
// Renders a live theme-tinted translucent glass sphere containing up to 10 miniature 3-4-3 app bubbles.

struct CoinInstance {
    transform: CoinTransform,
    merge_highlight: f32,
    mini_count: u32,
    mini_layers: array<u32, 12>,
};

@group(0) @binding(1)
var<storage, read> instances: array<CoinInstance>;

struct FolderOut {
    @builtin(position) position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) local_pos: vec3<f32>,
    @location(2) @interpolate(flat) part_id: f32,
    @location(3) view_dir: vec3<f32>,
    @location(4) @interpolate(flat) alpha: f32,
    @location(5) @interpolate(flat) hover_glow: f32,
    @location(6) @interpolate(flat) rot_xy: vec2<f32>,
    @location(7) @interpolate(flat) focus_ring: f32,
    @location(8) @interpolate(flat) merge_highlight: f32,
    @location(9) @interpolate(flat) instance_idx: u32,
};

const MINI_SLOTS = array<vec2f, 10>(
    vec2f(-0.43, 0.43), vec2f(0.0, 0.43), vec2f(0.43, 0.43),
    vec2f(-0.645, 0.0), vec2f(-0.215, 0.0), vec2f(0.215, 0.0), vec2f(0.645, 0.0),
    vec2f(-0.43, -0.43), vec2f(0.0, -0.43), vec2f(0.43, -0.43),
);

@vertex
fn vs_main(v: BubbleVertex, @builtin(instance_index) iid: u32) -> FolderOut {
    let inst = instances[iid].transform;

    let projected = project_coin(v, inst);
    var out: FolderOut;
    out.position = projected.position;
    out.world_normal = projected.world_normal;
    out.local_pos = v.position;
    out.part_id = v.part_id;
    out.view_dir = projected.view_dir;
    out.alpha = inst.alpha;
    out.hover_glow = inst.hover_glow;
    out.rot_xy = inst.rot_xy;
    out.focus_ring = inst.focus_ring;
    out.merge_highlight = instances[iid].merge_highlight;
    out.instance_idx = iid;
    return out;
}

@fragment
fn fs_main(in: FolderOut) -> @location(0) vec4<f32> {
    let n = normalize(in.world_normal);
    let v = normalize(in.view_dir);
    let ndotv = clamp(dot(n, v), 0.0, 1.0);
    let fresnel = pow(1.0 - ndotv, 2.55);

    let light_drift = scene.gyro_offset * (0.28 * scene.gyro_strength);
    let key_dir = normalize(vec3<f32>(-0.28 + light_drift.x, 0.68 - light_drift.y * 0.75, 0.92));
    let rim_light_dir = normalize(vec3<f32>(0.35 - light_drift.x * 0.6, -0.78 + light_drift.y * 0.5, 0.52));

    let p = in.local_pos.xy;
    let r = length(p);
    let is_rim = (in.part_id > 0.45 && in.part_id < 1.55);
    let is_back = (in.part_id >= 1.55);

    // Theme-tinted crystal glass palette (ultra-clear so live silk wave shines vividly through!)
    let theme_glass = mix(scene.theme_tint.rgb, vec3<f32>(0.72, 0.90, 1.0), 0.24);
    let theme_rim_col = mix(scene.theme_tint.rgb, vec3<f32>(0.92, 0.98, 1.0), 0.72);

    if (is_rim) {
        let diff = 0.60 + 0.40 * max(0.0, dot(n, key_dir));
        let h_vec = normalize(key_dir + v);
        let spec = pow(max(0.0, dot(n, h_vec)), 38.0) * 0.95 * scene.specular_intensity;
        let bevel_ridge = 0.82 + 0.18 * cos(in.local_pos.z * 28.0);
        let rim_rgb = clamp(
            theme_rim_col * diff * bevel_ridge + vec3<f32>(0.96, 0.99, 1.0) * (spec + fresnel * 0.36),
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );
        let rim_a = clamp((0.52 + 0.24 * fresnel + in.merge_highlight * 0.20) * in.alpha, 0.0, 0.88);
        return output_color(rim_rgb, rim_a);
    }

    // Translucent crystal glass base shell (matching PS Vita Screenshots 1 & 3: clear center, soft edge glow!)
    let inner_radial = pow(clamp(r, 0.0, 1.0), 2.85);
    let outer_edge_band = smoothstep(0.76, 0.99, r);
    let crisp_rim_line = smoothstep(0.925, 0.985, r);

    var shell_rgb = mix(
        scene.theme_deep.rgb * 0.55 + theme_glass * 0.34,
        theme_rim_col,
        inner_radial * 0.62 + outer_edge_band * 0.34,
    );
    var shell_alpha = mix(0.11, 0.42, inner_radial) + crisp_rim_line * 0.24 + in.merge_highlight * 0.18;

    var has_mini = 0.0;
    if (is_back) {
        shell_rgb = mix(shell_rgb, vec3<f32>(0.88, 0.93, 0.98), clamp(scene.back_frost_opacity, 0.35, 0.88));
        shell_alpha = clamp(shell_alpha + 0.32, 0.0, 0.88);
    } else {
        // Barrel lens refraction over the 3-4-3 miniature bubbles inside the crystal sphere
        let r2 = dot(p, p);
        let refract_scale = mix(1.0, 0.93 + 0.14 * r2, scene.lens_refraction);
        let warped_p = p * refract_scale;
        let zoom = max(0.75, scene.icon_crop_zoom);
        let mini_r = 0.198;
        let count = min(instances[in.instance_idx].mini_count, 10u);

        // A mini's mask ends at radius 0.198 * 1.01, less than half the 0.43 slot pitch.
        // Only the nearest slot can contribute color. Shadows have a separate, offset center.
        var nearest = 0u;
        var dist_sq = 4.0;
        var shadow_sq = 4.0;
        for (var i = 0u; i < count; i++) {
            let delta = warped_p - MINI_SLOTS[i];
            let d2 = dot(delta, delta);
            if (d2 < dist_sq) {
                dist_sq = d2;
                nearest = i;
            }
            let shadow = delta + vec2<f32>(0.0, 0.026);
            shadow_sq = min(shadow_sq, dot(shadow, shadow));
        }

        let shadow_r = mini_r * 1.12;
        let mini_shadow = exp(-shadow_sq / (shadow_r * shadow_r) * 2.8) * 0.30;
        let md = sqrt(dist_sq) / mini_r;
        let mask = 1.0 - smoothstep(0.91, 1.01, md);
        var mini_rgb = vec3<f32>(0.0);
        if (mask > 0.001) {
            let local_m = (warped_p - MINI_SLOTS[nearest]) / mini_r;
            let uv = vec2f(0.5) + local_m * vec2f(0.5, -0.5) / zoom;
            let m_uv = clamp(uv, vec2f(0.008), vec2f(0.992));
            let layer = i32(instances[in.instance_idx].mini_layers[nearest]);
            let sampled_lin = textureSampleLevel(icon_array, icon_sampler, m_uv, layer, 2.0).rgb;
            let ic = vibrant_icon(linear_to_srgb(sampled_lin), 0.10);
            // Mini spherical orb shading + crisp subtle glossy highlight
            let m_ao = 1.0 - 0.26 * pow(clamp(md, 0.0, 1.0), 2.1);
            let m_top = 1.0 + 0.06 * local_m.y;
            let m_spec_d = (local_m - vec2<f32>(-0.10, 0.48)) / vec2<f32>(0.50, 0.30);
            let m_spec = exp(-dot(m_spec_d, m_spec_d) * 2.5) * 0.28;
            let m_rim = smoothstep(0.76, 0.98, md) * 0.12;
            let shaded_m = clamp(ic * m_ao * m_top + vec3<f32>(1.0) * (m_spec + m_rim), vec3<f32>(0.0), vec3<f32>(1.0));

            mini_rgb = shaded_m * mask;
            has_mini = mask;
        }

        // Apply inner shadow onto crystal shell before compositing mini-bubbles
        shell_rgb = shell_rgb * (1.0 - mini_shadow * 0.55);
        shell_alpha = clamp(shell_alpha + mini_shadow * 0.20, 0.0, 0.90);

        // Composite opaque miniature bubbles inside the crystal sphere (Porter-Duff over)
        let out_a_pre = has_mini + shell_alpha * (1.0 - has_mini);
        let premul_c = mini_rgb * has_mini + shell_rgb * shell_alpha * (1.0 - has_mini);
        shell_rgb = premul_c / max(0.001, out_a_pre);
        shell_alpha = out_a_pre;
    }

    // Outer Crystal Glass Dome Specular, Clearcoat, Lower Caustic & Gossamer Rim
    // Keep specular veil crisp & light so miniature icons stay vibrant and never milky!
    let spec_sz = max(0.35, scene.specular_size);
    let dome_spec_center = vec2<f32>(
        -0.08 + light_drift.x * 0.42 + in.rot_xy.y * 0.35,
         0.58 - light_drift.y * 0.24 - in.rot_xy.x * 0.35,
    );
    let d_spec = (p - dome_spec_center) / vec2<f32>(0.54 * spec_sz, 0.26 * spec_sz);
    let dome_glow = exp(-dot(d_spec, d_spec) * 2.20) * (1.0 - smoothstep(0.56, 0.98, r));
    let upper_arc = smoothstep(0.34, 0.88, p.y)
        * (1.0 - smoothstep(0.78, 0.99, r))
        * (1.0 - smoothstep(0.0, 0.58, abs(p.x - light_drift.x * 0.25) * 0.90));
    let hover_spec_boost = 1.0 + in.hover_glow * 0.26 + in.merge_highlight * 0.40;
    let mini_attenuation = mix(1.0, 0.42, has_mini);
    let dome_crescent = (dome_glow * 0.24 + upper_arc * 0.14) * scene.specular_intensity * hover_spec_boost * mini_attenuation;

    let h_vec = normalize(key_dir + v);
    let clearcoat = pow(max(0.0, dot(n, h_vec)), 54.0 / spec_sz) * 0.26 * scene.specular_intensity * hover_spec_boost * mini_attenuation;

    let lower_arc = (1.0 - smoothstep(-0.88, -0.22, p.y)) * smoothstep(0.55, 0.95, r) * (1.0 - smoothstep(0.92, 1.01, r));
    let bottom_bounce = lower_arc * 0.38 * scene.bottom_bounce_glow * (1.0 + in.hover_glow * 0.22);

    let rim_catch = smoothstep(0.76, 0.99, r)
        * (0.20 + 0.42 * fresnel + in.hover_glow * 0.32 + in.merge_highlight * 0.55)
        * scene.rim_fresnel_glow;
    let back_rim_spec = pow(max(0.0, dot(n, normalize(rim_light_dir + v))), 20.0) * 0.14 * scene.bottom_bounce_glow;

    let glass_add = vec3<f32>(1.0) * (dome_crescent + clearcoat)
        + theme_rim_col * (bottom_bounce + back_rim_spec + rim_catch);

    var final_rgb = shell_rgb + (vec3<f32>(1.0) - shell_rgb * 0.45) * glass_add;
    var final_alpha = clamp(shell_alpha + (dome_crescent + clearcoat) * 0.45 + rim_catch * 0.54 + bottom_bounce * 0.36, 0.0, 0.96);

    // Bright icy-white merge halo or keyboard focus ring
    let ring_w = max(in.focus_ring * 0.85, in.merge_highlight);
    if (ring_w > 0.01) {
        let ring = smoothstep(0.84, 0.95, r) * (1.0 - smoothstep(0.95, 1.01, r));
        final_rgb = mix(final_rgb, vec3<f32>(0.96, 0.99, 1.0), ring * ring_w);
        final_alpha = clamp(final_alpha + ring * 0.35 * ring_w, 0.0, 1.0);
    }

    final_rgb = clamp(final_rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let out_a = clamp(final_alpha * in.alpha, 0.0, 1.0);
    return output_color(final_rgb, out_a);
}
