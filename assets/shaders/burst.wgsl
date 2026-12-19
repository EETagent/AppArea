// Instanced 15-Shell Radial Zoom-Blur Launch Fly-Out Burst (1 draw call)
// Uses disjoint per-shell Z-slices with Hardware Early-Z and optical parity with `bubble.wgsl`
// (attenuated by `is_echo_shell`) so WindUp -> FlyOut has zero specular or brightness pop.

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
};

struct BubbleInstance {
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
    is_echo_shell: f32,
    focus_ring: f32,
    icon_layer: u32,
};

@group(0) @binding(0)
var<uniform> scene: SceneUniforms;

@group(0) @binding(1)
var<storage, read> instances: array<BubbleInstance>;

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

struct BurstOut {
    @builtin(position) position: vec4<f32>,
    @location(0) local_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) view_dir: vec3<f32>,
    @location(3) @interpolate(flat) part_id: f32,
    @location(4) @interpolate(flat) alpha: f32,
    @location(5) @interpolate(flat) hover_glow: f32,
    @location(6) @interpolate(flat) rot_xy: vec2<f32>,
    @location(7) @interpolate(flat) is_echo_shell: f32,
    @location(8) @interpolate(flat) icon_layer: u32,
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

@vertex
fn vs_main(v: BubbleVertex, @builtin(instance_index) iid: u32) -> BurstOut {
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

    var out: BurstOut;
    out.position = vec4<f32>(ndc, ndc_z, 1.0);
    out.local_pos = v.position;
    out.world_normal = rot_n;
    out.view_dir = normalize(vec3<f32>(-rot_p.xy * 0.22, cam_dist - rot_p.z));
    out.part_id = v.part_id;
    out.alpha = inst.alpha;
    out.hover_glow = inst.hover_glow;
    out.rot_xy = vec2<f32>(inst.rot_x, inst.rot_y);
    out.is_echo_shell = inst.is_echo_shell;
    out.icon_layer = inst.icon_layer;
    return out;
}

@fragment
fn fs_main(in: BurstOut) -> @location(0) vec4<f32> {
    // Invisible shells (`alpha <= 0.001`) are culled on CPU so Early-Z remains enabled.
    let n = normalize(in.world_normal);
    let v = normalize(in.view_dir);
    let ndotv = clamp(dot(n, v), 0.0, 1.0);
    let fresnel = pow(1.0 - ndotv, 2.8);

    let light_drift = scene.gyro_offset * (0.28 * scene.gyro_strength);
    let key_dir = normalize(vec3<f32>(-0.28 + light_drift.x, 0.68 - light_drift.y * 0.75, 0.92));

    let p = in.local_pos.xy;
    let r = length(p);
    let layer = i32(in.icon_layer);

    let is_rim = (in.part_id > 0.45 && in.part_id < 1.55);
    let is_back = (in.part_id >= 1.55);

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

    let sampled_lin = textureSampleGrad(icon_array, icon_sampler, sample_uv, layer, sample_dx, sample_dy).rgb;
    let sampled_srgb = linear_to_srgb(sampled_lin);

    var final_rgb: vec3<f32>;

    if (is_rim) {
        let glass_base = mix(sampled_srgb, vec3<f32>(0.86, 0.91, 0.97), 0.68);
        let diff = 0.62 + 0.38 * max(0.0, dot(n, key_dir));
        let bevel_ridge = 0.78 + 0.22 * cos(in.local_pos.z * 28.0);
        let rim_sheen = fresnel * 0.38 * scene.rim_fresnel_glow * 0.45;
        final_rgb = glass_base * diff * bevel_ridge + vec3<f32>(0.96, 0.99, 1.0) * rim_sheen;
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
        let glass_highlight = vec3<f32>(1.0) * (dome_glow * 0.48 * scene.specular_intensity) * spec_mask;
        let rim_catch = smoothstep(0.76, 0.99, r) * (0.15 + 0.34 * fresnel) * scene.rim_fresnel_glow;
        let glass_rim = vec3<f32>(0.92, 0.97, 1.0) * rim_catch * spec_mask;

        final_rgb = shaded + (vec3<f32>(1.0) - shaded * 0.48) * glass_highlight + glass_rim;
    }

    final_rgb = clamp(final_rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let out_rgb = select(final_rgb, srgb_to_linear(final_rgb), scene.target_is_srgb > 0.5);
    return vec4<f32>(out_rgb * in.alpha, in.alpha);
}
