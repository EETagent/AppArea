// Instanced True 3D Beveled Lenticular Glass Orbs (1 draw call on procedural coin mesh)
// Samples zero-bleed mipmapped `texture_2d_array<f32>` (Rgba8UnormSrgb).

struct CoinInstance {
    transform: CoinTransform,
    _pad: u32,
    icon_layer: u32,
};

@group(0) @binding(1)
var<storage, read> instances: array<CoinInstance>;

@vertex
fn vs_main(v: BubbleVertex, @builtin(instance_index) iid: u32) -> CoinOut {
    return project_coin(v, instances[iid].transform, instances[iid].icon_layer, 0.0);
}

fn shade_bubble(in: CoinOut, burst: bool) -> vec4f {
    // Invisible instances (`alpha <= 0.001`) are culled on CPU so Early-Z remains enabled.
    let light = coin_light(in, 2.8);
    let p = in.local_pos.xy;
    let radius_sq = dot(p, p);
    let r = sqrt(radius_sq);
    let layer = i32(in.index);

    let is_rim = in.part_id == 1.0;
    let is_back = in.part_id == 2.0;

    // Take derivatives before selecting a face so 2x2 quads at seams use a continuous UV.
    let zoom = max(0.65, scene.icon_crop_zoom);
    let warped = p * mix(1.0, 0.90 + 0.22 * radius_sq, scene.lens_refraction);
    let offset = warped * 0.5 / zoom;
    var uv = clamp(vec2f(0.5 + offset.x, 0.5 - offset.y), vec2f(0.002), vec2f(0.998));
    var dx = dpdx(uv);
    var dy = dpdy(uv);
    if (is_rim) {
        uv = 0.5 + p / max(0.0001, r) * vec2f(0.36, -0.36);
        dx = vec2f(0.016, 0.0);
        dy = vec2f(0.0, 0.016);
    } else if (is_back) {
        uv.x = 1.0 - uv.x;
        dx.x = -dx.x;
        dy.x = -dy.x;
    }

    let sampled_lin = textureSampleGrad(icon_array, icon_sampler, uv, layer, dx, dy).rgb;
    let sampled_srgb = linear_to_srgb(sampled_lin);

    var final_rgb: vec3f;

    if (is_rim) {
        let glass_base = mix(sampled_srgb, vec3f(0.86, 0.91, 0.97), 0.68);
        let diff = 0.62 + 0.38 * light.diffuse;
        let bevel_ridge = 0.78 + 0.22 * cos(in.local_pos.z * 28.0);
        let rim_sheen = light.fresnel * 0.38 * scene.rim_fresnel_glow;
        var highlight = rim_sheen * 0.45;
        if (!burst) {
            let spec = pow(light.specular, 32.0) * 1.05 * scene.specular_intensity;
            highlight = spec + rim_sheen;
        }
        final_rgb = glass_base * diff * bevel_ridge + vec3f(0.96, 0.99, 1.0) * highlight;
    } else {
        var icon_col = vibrant_icon(sampled_srgb, in.hover_glow * 0.08);
        if (is_back) {
            let milky_glass = vec3f(0.88, 0.92, 0.96);
            let frost = clamp(scene.back_frost_opacity + 0.14 * radius_sq, 0.15, 0.96);
            icon_col = mix(icon_col, milky_glass, frost);
        }

        let sphere_light = 0.85 + 0.19 * light.diffuse + in.hover_glow * 0.04;
        let top_to_bot = 1.0 + 0.045 * p.y;
        let rim_ao = 1.0 - 0.27 * pow(saturate(r), 2.45);
        let shaded = icon_col * sphere_light * top_to_bot * rim_ao;

        let spec_sz = max(0.35, scene.specular_size);
        let dome_spec_center = vec2f(
            -0.08 + light.drift.x * 0.42 + in.rot_xy.y * 0.35,
             0.50 - light.drift.y * 0.26 - in.rot_xy.x * 0.35,
        );
        let d_spec = (p - dome_spec_center) / vec2f(0.58 * spec_sz, 0.33 * spec_sz);
        let dome_glow = exp(-dot(d_spec, d_spec) * 1.85) * (1.0 - smoothstep(0.54, 0.98, r));
        if (burst) {
            let spec_mask = 0.45;
            let glass_highlight = vec3f(1.0) * (dome_glow * 0.48 * scene.specular_intensity) * spec_mask;
            let rim_catch = smoothstep(0.76, 0.99, r) * (0.15 + 0.34 * light.fresnel) * scene.rim_fresnel_glow;
            let glass_rim = vec3f(0.92, 0.97, 1.0) * rim_catch * spec_mask;

            final_rgb = shaded + (vec3f(1.0) - shaded * 0.48) * glass_highlight + glass_rim;
        } else {
            let upper_arc = smoothstep(0.14, 0.78, p.y)
                * (1.0 - smoothstep(0.70, 0.99, r))
                * (1.0 - smoothstep(0.0, 0.58, abs(p.x - light.drift.x * 0.25) * 0.88));
            let hover_spec_boost = 1.0 + in.hover_glow * 0.24;
            let dome_crescent = (dome_glow * 0.48 + upper_arc * 0.20) * scene.specular_intensity * hover_spec_boost;

            let clearcoat = pow(light.specular, 42.0 / spec_sz) * 0.48 * scene.specular_intensity * hover_spec_boost;

            let lower_arc = (1.0 - smoothstep(-0.84, -0.14, p.y))
                * smoothstep(0.42, 0.93, r)
                * (1.0 - smoothstep(0.90, 1.01, r));
            let bottom_bounce = lower_arc * 0.42 * scene.bottom_bounce_glow * (1.0 + in.hover_glow * 0.20);
            let bounce_tint = mix(icon_col + vec3f(0.30), vec3f(0.88, 0.96, 1.0), 0.56);

            let rim_catch = smoothstep(0.76, 0.99, r)
                * (0.15 + 0.34 * light.fresnel + in.hover_glow * 0.40) * scene.rim_fresnel_glow;
            let back_rim_spec = pow(light.rim_specular, 18.0) * 0.16 * scene.bottom_bounce_glow;

            let glass_highlight = vec3f(1.0) * (dome_crescent + clearcoat);
            let glass_bounce = bounce_tint * (bottom_bounce + back_rim_spec);
            let glass_rim = vec3f(0.92, 0.97, 1.0) * rim_catch;

            final_rgb = shaded + (vec3f(1.0) - shaded * 0.48) * glass_highlight + glass_bounce + glass_rim;

            // Crisp subtle keyboard focus ring (auto-hidden on mouse/touch activity)
            if (in.focus_ring > 0.01) {
                let ring = smoothstep(0.84, 0.94, r) * (1.0 - smoothstep(0.95, 1.01, r));
                final_rgb = mix(final_rgb, vec3f(0.94, 0.99, 1.0), ring * 0.85 * in.focus_ring);
            }
        }
    }

    final_rgb = saturate(final_rgb);
    return output_color(final_rgb, in.alpha);
}

// Separate entry points keep the lighter 15-shell shading a pipeline-time choice.
@fragment
fn fs_main(in: CoinOut) -> @location(0) vec4f {
    return shade_bubble(in, false);
}

@fragment
fn fs_burst(in: CoinOut) -> @location(0) vec4f {
    return shade_bubble(in, true);
}
