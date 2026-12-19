// Opened PS Vita Folder Giant Translucent Crystal Sphere Backdrop (1 fullscreen draw call)
// Matches PS Vita LiveArea opened folder sphere: subtle peripheral vignette + massive translucent
// crystal orb with luminous inner Fresnel halo, crisp icy-white outer rim, and upper glass sheen.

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
    target_is_srgb: f32,
    _pad0: f32,
    theme_tint: vec4<f32>,
    theme_deep: vec4<f32>,
};

struct FolderSphereInstance {
    center_px: vec2<f32>,
    radius_px: f32,
    progress: f32,
};

@group(0) @binding(0)
var<uniform> scene: SceneUniforms;

@group(0) @binding(1)
var<storage, read> spheres: array<FolderSphereInstance>;

struct SphereOut {
    @builtin(position) position: vec4<f32>,
    @location(0) screen_px: vec2<f32>,
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped / 12.92;
    let high = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(low, high, clamped > vec3<f32>(0.04045));
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> SphereOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>( 3.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    let ndc = pos[vid];
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);

    var out: SphereOut;
    out.position = vec4<f32>(ndc, 0.96, 1.0);
    out.screen_px = uv * scene.viewport_size;
    return out;
}

@fragment
fn fs_main(in: SphereOut) -> @location(0) vec4<f32> {
    let sp = spheres[0];
    let prog = clamp(sp.progress, 0.0, 1.0);
    if (prog <= 0.001 || sp.radius_px <= 1.0) {
        discard;
    }

    let p = (in.screen_px - sp.center_px) / sp.radius_px;
    let r = length(p);
    let aa = max(0.0025, 1.35 / sp.radius_px);

    // Subtle dark-tinted peripheral backdrop dimming + soft outer contact shadow around sphere
    let outside_mask = smoothstep(1.0 - aa, 1.0 + aa, r);
    let outer_shadow = exp(-pow(max(0.0, r - 1.0) / 0.055, 2.0)) * 0.22 * outside_mask;
    let bg_dim_a = (0.09 * outside_mask + outer_shadow) * prog;
    let bg_dim_col = scene.theme_deep.rgb * 0.28;

    // Inside the giant ultra-clear PS Vita crystal sphere (Screenshot 2: deep blue & wave shine right through!)
    let inside_mask = 1.0 - outside_mask;
    let glass_tint = mix(scene.theme_tint.rgb, vec3<f32>(0.74, 0.90, 1.0), 0.34);
    let rim_white = mix(scene.theme_tint.rgb, vec3<f32>(0.92, 0.97, 1.0), 0.68);

    // Velvety luminous inner Fresnel halo hugging the inside of the giant crystal circle
    let r_clamped = clamp(r, 0.0, 1.0);
    let broad_halo = pow(r_clamped, 3.8) * 0.23;
    let inner_rim_glow = pow(r_clamped, 10.5) * 0.30;
    let outer_lip = exp(-pow((r - 0.996) / max(0.0045, aa * 1.8), 2.0)) * 0.54;

    // Subtle translucent upper-dome glass sheen & lower caustic (screen +Y is DOWN, so top is p.y < 0)
    let top_crescent = smoothstep(-0.22, -0.88, p.y)
        * smoothstep(0.99, 0.68, r)
        * (1.0 - smoothstep(0.0, 0.72, abs(p.x - scene.gyro_offset.x * 0.08)));
    let lower_caustic = smoothstep(0.32, 0.94, p.y)
        * smoothstep(0.70, 0.985, r)
        * smoothstep(1.01, 0.96, r)
        * 0.22;

    // Ultra-clear crystal glass interior (0.055 base tint) so live silk waves flow unimpeded!
    let center_fill_a = 0.055;
    let sphere_a = clamp(
        (center_fill_a + broad_halo + inner_rim_glow + top_crescent * 0.07 + lower_caustic * 0.16) * inside_mask
            + outer_lip * 0.62,
        0.0,
        0.72,
    ) * prog;

    let sphere_col = clamp(
        mix(glass_tint * 0.78, rim_white, clamp(broad_halo * 1.5 + inner_rim_glow * 1.4 + outer_lip, 0.0, 1.0))
            + vec3<f32>(1.0) * (top_crescent * 0.16 + outer_lip * 0.24 + lower_caustic * 0.18),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );

    // Combine sphere + outside vignette cleanly
    let total_a = clamp(sphere_a + bg_dim_a * (1.0 - sphere_a), 0.0, 1.0);
    if (total_a <= 0.001) {
        discard;
    }
    let premul_srgb = sphere_col * sphere_a + bg_dim_col * bg_dim_a * (1.0 - sphere_a);
    let final_srgb = clamp(premul_srgb / max(0.001, total_a), vec3<f32>(0.0), vec3<f32>(1.0));
    let out_rgb = select(final_srgb, srgb_to_linear(final_srgb), scene.target_is_srgb > 0.5);
    return vec4<f32>(out_rgb * total_a, total_a);
}
