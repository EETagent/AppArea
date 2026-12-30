// Opened PS Vita Folder Giant Translucent Crystal Sphere Backdrop (1 fullscreen draw call)
// Matches PS Vita LiveArea opened folder sphere: subtle peripheral vignette + massive translucent
// crystal orb with luminous inner Fresnel halo, crisp icy-white outer rim, and upper glass sheen.

struct FolderSphereInstance {
    center_px: vec2f,
    radius_px: f32,
    progress: f32,
};

@group(0) @binding(1)
var<storage, read> spheres: array<FolderSphereInstance>;

struct SphereOut {
    @builtin(position) position: vec4f,
    @location(0) screen_px: vec2f,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> SphereOut {
    let uv = vec2f(f32(vid & 1u), f32(vid == 0u)) * 2.0;
    let ndc = uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    return SphereOut(vec4f(ndc, 0.96, 1.0), uv * scene.viewport_size);
}

@fragment
fn fs_main(in: SphereOut) -> @location(0) vec4f {
    let sp = spheres[0];
    let prog = saturate(sp.progress);
    if (prog <= 0.001 || sp.radius_px <= 1.0) {
        discard;
    }

    let p = (in.screen_px - sp.center_px) / sp.radius_px;
    let r = length(p);
    let aa = max(0.0025, 1.35 / sp.radius_px);

    // Subtle dark-tinted peripheral backdrop dimming + soft outer contact shadow around sphere
    let bg_dim_col = scene.theme_deep.rgb * 0.28;
    let lip_width = max(0.0045, aa * 1.8);
    // Beyond four Gaussian widths only the uniform vignette is visible.
    if (r > 1.0 + 4.0 * max(0.055, lip_width)) {
        if (0.09 * prog <= 0.001) { discard; }
        return output_color(bg_dim_col, 0.09 * prog);
    }
    let outside_mask = smoothstep(1.0 - aa, 1.0 + aa, r);
    let outer_shadow = gaussian(max(0.0, r - 1.0) / 0.055) * 0.22 * outside_mask;
    let bg_dim_a = (0.09 * outside_mask + outer_shadow) * prog;

    // Inside the giant ultra-clear PS Vita crystal sphere (Screenshot 2: deep blue & wave shine right through!)
    let inside_mask = 1.0 - outside_mask;
    let glass_tint = mix(scene.theme_tint.rgb, vec3f(0.74, 0.90, 1.0), 0.34);
    let rim_white = mix(scene.theme_tint.rgb, vec3f(0.92, 0.97, 1.0), 0.68);

    // Velvety luminous inner Fresnel halo hugging the inside of the giant crystal circle
    let r_clamped = saturate(r);
    let broad_halo = pow(r_clamped, 3.8) * 0.23;
    let inner_rim_glow = pow(r_clamped, 10.5) * 0.30;
    let outer_lip = gaussian((r - 0.996) / lip_width) * 0.54;

    // Subtle translucent upper-dome glass sheen & lower caustic (screen +Y is DOWN, so top is p.y < 0)
    let top_crescent = (1.0 - smoothstep(-0.88, -0.22, p.y))
        * (1.0 - smoothstep(0.68, 0.99, r))
        * (1.0 - smoothstep(0.0, 0.72, abs(p.x - scene.gyro_offset.x * 0.08)));
    let lower_caustic = smoothstep(0.32, 0.94, p.y)
        * smoothstep(0.70, 0.985, r)
        * (1.0 - smoothstep(0.96, 1.01, r))
        * 0.22;

    // Ultra-clear crystal glass interior (0.055 base tint) so live silk waves flow unimpeded!
    let center_fill_a = 0.055;
    let sphere_a = clamp(
        (center_fill_a + broad_halo + inner_rim_glow + top_crescent * 0.07 + lower_caustic * 0.16) * inside_mask
            + outer_lip * 0.62,
        0.0,
        0.72,
    ) * prog;

    let rim = saturate(broad_halo * 1.5 + inner_rim_glow * 1.4 + outer_lip);
    let highlight = top_crescent * 0.16 + outer_lip * 0.24 + lower_caustic * 0.18;
    let sphere_col = saturate(mix(glass_tint * 0.78, rim_white, rim) + highlight);

    // Combine sphere + outside vignette cleanly
    let total_a = saturate(sphere_a + bg_dim_a * (1.0 - sphere_a));
    if (total_a <= 0.001) {
        discard;
    }
    let premul_srgb = sphere_col * sphere_a + bg_dim_col * bg_dim_a * (1.0 - sphere_a);
    let final_srgb = saturate(premul_srgb / total_a);
    return output_color(final_srgb, total_a);
}
