// Instanced True 3D Translucent Crystal PS Vita Folder Orbs (1 draw call on procedural coin mesh)
// Renders a live theme-tinted translucent glass sphere containing up to 10 miniature 3-4-3 app bubbles.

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

struct FolderBubbleInstance {
    center_px: vec2<f32>,
    squash_xy: vec2<f32>,
    radius_px: f32,
    scale: f32,
    alpha: f32,
    hover_glow: f32,
    rot_x: f32,
    rot_y: f32,
    rot_z: f32,
    z_slice_base: f32,
    z_slice_width: f32,
    focus_ring: f32,
    merge_highlight: f32,
    mini_count: u32,
    // Packed up to 10 icon_array layer indices across 3 vec4<u32> words (16-byte aligned)
    mini_layers_0: vec4<u32>,
    mini_layers_1: vec4<u32>,
    mini_layers_2: vec4<u32>,
};

@group(0) @binding(0)
var<uniform> scene: SceneUniforms;

@group(0) @binding(1)
var<storage, read> instances: array<FolderBubbleInstance>;

@group(1) @binding(0)
var icon_array: texture_2d_array<f32>;

@group(1) @binding(1)
var icon_sampler: sampler;

struct BubbleVertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) part_id: f32,
};

struct FolderOut {
    @builtin(position) position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) local_pos: vec3<f32>,
    @location(2) part_id: f32,
    @location(3) view_dir: vec3<f32>,
    @location(4) alpha: f32,
    @location(5) hover_glow: f32,
    @location(6) rot_xy: vec2<f32>,
    @location(7) focus_ring: f32,
    @location(8) merge_highlight: f32,
    @location(9) @interpolate(flat) instance_idx: u32,
};

fn rotation_xyz(rx: f32, ry: f32, rz: f32) -> mat3x3<f32> {
    let cx = cos(rx);
    let sx = sin(rx);
    let cy = cos(ry);
    let sy = sin(ry);
    let cz = cos(rz);
    let sz = sin(rz);

    let mx = mat3x3<f32>(
        vec3<f32>(1.0, 0.0, 0.0),
        vec3<f32>(0.0, cx, sx),
        vec3<f32>(0.0, -sx, cx),
    );
    let my = mat3x3<f32>(
        vec3<f32>(cy, 0.0, -sy),
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(sy, 0.0, cy),
    );
    let mz = mat3x3<f32>(
        vec3<f32>(cz, sz, 0.0),
        vec3<f32>(-sz, cz, 0.0),
        vec3<f32>(0.0, 0.0, 1.0),
    );
    return mz * my * mx;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped / 12.92;
    let high = pow((clamped + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(low, high, clamped > vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped * 12.92;
    let high = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(low, high, clamped > vec3<f32>(0.0031308));
}

fn mini_layer_at(inst: FolderBubbleInstance, idx: u32) -> u32 {
    switch idx {
        case 0u: { return inst.mini_layers_0.x; }
        case 1u: { return inst.mini_layers_0.y; }
        case 2u: { return inst.mini_layers_0.z; }
        case 3u: { return inst.mini_layers_0.w; }
        case 4u: { return inst.mini_layers_1.x; }
        case 5u: { return inst.mini_layers_1.y; }
        case 6u: { return inst.mini_layers_1.z; }
        case 7u: { return inst.mini_layers_1.w; }
        case 8u: { return inst.mini_layers_2.x; }
        default: { return inst.mini_layers_2.y; }
    }
}

fn mini_slot_pos(idx: u32) -> vec2<f32> {
    switch idx {
        case 0u: { return vec2<f32>(-0.43,  0.43); }
        case 1u: { return vec2<f32>( 0.00,  0.43); }
        case 2u: { return vec2<f32>( 0.43,  0.43); }
        case 3u: { return vec2<f32>(-0.645, 0.00); }
        case 4u: { return vec2<f32>(-0.215, 0.00); }
        case 5u: { return vec2<f32>( 0.215, 0.00); }
        case 6u: { return vec2<f32>( 0.645, 0.00); }
        case 7u: { return vec2<f32>(-0.43, -0.43); }
        case 8u: { return vec2<f32>( 0.00, -0.43); }
        default: { return vec2<f32>( 0.43, -0.43); }
    }
}

@vertex
fn vs_main(v: BubbleVertex, @builtin(instance_index) iid: u32) -> FolderOut {
    let inst = instances[iid];

    let thickness_mul = max(0.25, scene.coin_thickness / 0.15);
    let scale_vec = vec3<f32>(inst.squash_xy.x, inst.squash_xy.y, thickness_mul);
    let local_p = v.position * scale_vec;
    let local_n = normalize(v.normal / scale_vec);

    let rot = rotation_xyz(inst.rot_x, inst.rot_y, inst.rot_z);
    let rot_p = rot * local_p;
    let rot_n = normalize(rot * local_n);

    let cam_dist = 4.65;
    let inv_z = cam_dist / max(0.65, cam_dist - rot_p.z);
    let proj_xy = rot_p.xy * inv_z;

    let effective_r = inst.radius_px * inst.scale;
    let px = vec2<f32>(
        inst.center_px.x + proj_xy.x * effective_r,
        inst.center_px.y - proj_xy.y * effective_r,
    );

    let vp = max(scene.viewport_size, vec2<f32>(1.0));
    let ndc = vec2<f32>(
        (px.x / vp.x) * 2.0 - 1.0,
        1.0 - (px.y / vp.y) * 2.0,
    );

    let norm_depth = clamp(0.5 - rot_p.z * 0.32, 0.02, 0.98);
    let ndc_z = inst.z_slice_base + norm_depth * inst.z_slice_width;

    var out: FolderOut;
    out.position = vec4<f32>(ndc, ndc_z, 1.0);
    out.world_normal = rot_n;
    out.local_pos = v.position;
    out.part_id = v.part_id;
    out.view_dir = normalize(vec3<f32>(-rot_p.xy * 0.22, cam_dist - rot_p.z));
    out.alpha = inst.alpha;
    out.hover_glow = inst.hover_glow;
    out.rot_xy = vec2<f32>(inst.rot_x, inst.rot_y);
    out.focus_ring = inst.focus_ring;
    out.merge_highlight = inst.merge_highlight;
    out.instance_idx = iid;
    return out;
}

@fragment
fn fs_main(in: FolderOut) -> @location(0) vec4<f32> {
    if (in.alpha <= 0.001) {
        discard;
    }

    let inst = instances[in.instance_idx];
    let n = normalize(in.world_normal);
    let v = normalize(in.view_dir);
    let ndotv = max(0.0, dot(n, v));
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
        let out_rgb = select(rim_rgb, srgb_to_linear(rim_rgb), scene.target_is_srgb > 0.5);
        return vec4<f32>(out_rgb * rim_a, rim_a);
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
        let count = min(inst.mini_count, 10u);

        // Soft inner drop shadows + crisp saturated 3-4-3 miniature circular app bubbles
        var mini_shadow = 0.0;
        var mini_rgb = vec3<f32>(0.0);

        for (var i: u32 = 0u; i < count; i = i + 1u) {
            let slot_c = mini_slot_pos(i);

            // Tiny inner contact shadow slightly below each mini-orb
            let d_sh = length((warped_p - (slot_c + vec2<f32>(0.0, -0.026))) / (mini_r * 1.12));
            mini_shadow = max(mini_shadow, exp(-d_sh * d_sh * 2.8) * 0.30);

            let local_m = (warped_p - slot_c) / mini_r;
            let md = length(local_m);
            if (md < 1.05) {
                let m_mask = 1.0 - smoothstep(0.91, 1.01, md);
                if (m_mask > 0.001) {
                    let m_uv = clamp(
                        vec2<f32>(
                            0.5 + (local_m.x * 0.5) / zoom,
                            0.5 - (local_m.y * 0.5) / zoom,
                        ),
                        vec2<f32>(0.008),
                        vec2<f32>(0.992),
                    );
                    let layer = i32(mini_layer_at(inst, i));
                    let sampled_lin = textureSampleLevel(icon_array, icon_sampler, m_uv, layer, 2.0).rgb;
                    var ic = linear_to_srgb(sampled_lin);
                    let luma = dot(ic, vec3<f32>(0.2126, 0.7152, 0.0722));
                    ic = clamp(mix(vec3<f32>(luma), ic, scene.icon_vibrancy + 0.10), vec3<f32>(0.0), vec3<f32>(1.0));

                    // Mini spherical orb shading + crisp subtle glossy highlight
                    let m_ao = 1.0 - 0.26 * pow(clamp(md, 0.0, 1.0), 2.1);
                    let m_top = 1.0 + 0.06 * local_m.y;
                    let m_spec_d = (local_m - vec2<f32>(-0.10, 0.48)) / vec2<f32>(0.50, 0.30);
                    let m_spec = exp(-dot(m_spec_d, m_spec_d) * 2.5) * 0.28;
                    let m_rim = smoothstep(0.76, 0.98, md) * 0.12;
                    let shaded_m = clamp(ic * m_ao * m_top + vec3<f32>(1.0) * (m_spec + m_rim), vec3<f32>(0.0), vec3<f32>(1.0));

                    mini_rgb = mix(mini_rgb, shaded_m, m_mask);
                    has_mini = clamp(has_mini + m_mask * (1.0 - has_mini), 0.0, 1.0);
                }
            }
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
    let dome_glow = exp(-dot(d_spec, d_spec) * 2.20) * smoothstep(0.98, 0.56, r);
    let upper_arc = smoothstep(0.34, 0.88, p.y)
        * smoothstep(0.99, 0.78, r)
        * (1.0 - smoothstep(0.0, 0.58, abs(p.x - light_drift.x * 0.25) * 0.90));
    let hover_spec_boost = 1.0 + in.hover_glow * 0.26 + in.merge_highlight * 0.40;
    let mini_attenuation = mix(1.0, 0.42, has_mini);
    let dome_crescent = (dome_glow * 0.24 + upper_arc * 0.14) * scene.specular_intensity * hover_spec_boost * mini_attenuation;

    let h_vec = normalize(key_dir + v);
    let clearcoat = pow(max(0.0, dot(n, h_vec)), 54.0 / spec_sz) * 0.26 * scene.specular_intensity * hover_spec_boost * mini_attenuation;

    let lower_arc = smoothstep(-0.22, -0.88, p.y) * smoothstep(0.55, 0.95, r) * smoothstep(1.01, 0.92, r);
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
        let ring = smoothstep(0.84, 0.95, r) * smoothstep(1.01, 0.95, r);
        final_rgb = mix(final_rgb, vec3<f32>(0.96, 0.99, 1.0), ring * ring_w);
        final_alpha = clamp(final_alpha + ring * 0.35 * ring_w, 0.0, 1.0);
    }

    final_rgb = clamp(final_rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let out_a = clamp(final_alpha * in.alpha, 0.0, 1.0);
    let out_rgb = select(final_rgb, srgb_to_linear(final_rgb), scene.target_is_srgb > 0.5);
    return vec4<f32>(out_rgb * out_a, out_a);
}
