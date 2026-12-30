@group(1) @binding(0)
var icon_array: texture_2d_array<f32>;

@group(1) @binding(1)
var icon_sampler: sampler;

struct BubbleVertex {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) part_id: f32,
};

fn linear_to_srgb(c: vec3f) -> vec3f {
    let clamped = saturate(c);
    let low = clamped * 12.92;
    let high = 1.055 * pow(clamped, vec3f(1.0 / 2.4)) - vec3f(0.055);
    return select(low, high, clamped > vec3f(0.0031308));
}

fn vibrant_icon(rgb: vec3f, boost: f32) -> vec3f {
    let luma = dot(rgb, vec3f(0.2126, 0.7152, 0.0722));
    return saturate(mix(vec3f(luma), rgb, scene.icon_vibrancy + boost));
}

struct CoinTransform {
    center_px: vec2f,
    squash_xy: vec2f,
    radius_px: f32,
    scale: f32,
    alpha: f32,
    hover_glow: f32,
    rot_xy: vec2f,
    z_slice_base: f32,
    z_slice_width: f32,
    focus_ring: f32,
    rotation: array<f32, 9>, // Packed columns, without mat3x3's 16-byte column stride.
};

struct CoinOut {
    @builtin(position) position: vec4f,
    @location(0) world_normal: vec3f,
    @location(1) local_pos: vec3f,
    @location(2) @interpolate(flat) part_id: f32,
    @location(3) view_dir: vec3f,
    @location(4) @interpolate(flat) alpha: f32,
    @location(5) @interpolate(flat) hover_glow: f32,
    @location(6) @interpolate(flat) rot_xy: vec2f,
    @location(7) @interpolate(flat) focus_ring: f32,
    @location(8) @interpolate(flat) index: u32, // Icon layer or folder instance.
    @location(9) @interpolate(flat) merge_highlight: f32,
};

fn project_coin(v: BubbleVertex, inst: CoinTransform, index: u32, merge: f32) -> CoinOut {
    let thickness_mul = max(0.25, scene.coin_thickness / 0.15);
    let scale_vec = vec3f(inst.squash_xy, thickness_mul);
    let local_p = v.position * scale_vec;
    let local_n = v.normal / scale_vec;

    let m = inst.rotation;
    let rot = mat3x3f(m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8]);
    let rot_p = rot * local_p;
    let rot_n = normalize(rot * local_n);

    let cam_dist = 4.65;
    let inv_z = cam_dist / max(0.65, cam_dist - rot_p.z);
    let proj_xy = rot_p.xy * inv_z;

    let effective_r = inst.radius_px * inst.scale;
    let px = vec2f(inst.center_px.x + proj_xy.x * effective_r,
                   inst.center_px.y - proj_xy.y * effective_r);

    let norm_depth = clamp(0.5 - rot_p.z * 0.32, 0.02, 0.98);
    let ndc_z = inst.z_slice_base + norm_depth * inst.z_slice_width;

    let view = normalize(vec3f(-rot_p.xy * 0.22, cam_dist - rot_p.z));
    return CoinOut(vec4f(screen_ndc(px), ndc_z, 1.0), rot_n, v.position, v.part_id, view,
                   inst.alpha, inst.hover_glow, inst.rot_xy, inst.focus_ring, index, merge);
}

struct CoinLight {
    drift: vec2f,
    diffuse: f32,
    specular: f32,
    rim_specular: f32,
    fresnel: f32,
};

fn coin_light(in: CoinOut, power: f32) -> CoinLight {
    let n = normalize(in.world_normal);
    let v = normalize(in.view_dir);
    let d = scene.gyro_offset * (0.28 * scene.gyro_strength);
    let key = normalize(vec3f(-0.28 + d.x, 0.68 - d.y * 0.75, 0.92));
    let rim = normalize(vec3f(0.35 - d.x * 0.6, -0.78 + d.y * 0.5, 0.52));
    return CoinLight(d, max(0.0, dot(n, key)), max(0.0, dot(n, normalize(key + v))),
                     max(0.0, dot(n, normalize(rim + v))), pow(1.0 - saturate(dot(n, v)), power));
}
