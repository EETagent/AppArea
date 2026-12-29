@group(1) @binding(0)
var icon_array: texture_2d_array<f32>;

@group(1) @binding(1)
var icon_sampler: sampler;

struct BubbleVertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) part_id: f32,
};

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped * 12.92;
    let high = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(low, high, clamped > vec3<f32>(0.0031308));
}

fn vibrant_icon(rgb: vec3<f32>, boost: f32) -> vec3<f32> {
    let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    return saturate(mix(vec3<f32>(luma), rgb, scene.icon_vibrancy + boost));
}

struct CoinTransform {
    center_px: vec2<f32>,
    squash_xy: vec2<f32>,
    radius_px: f32,
    scale: f32,
    alpha: f32,
    hover_glow: f32,
    rot_xy: vec2<f32>,
    z_slice_base: f32,
    z_slice_width: f32,
    focus_ring: f32,
    rotation: array<f32, 9>, // Packed columns, without mat3x3's 16-byte column stride.
};

struct CoinProjection {
    position: vec4<f32>,
    world_normal: vec3<f32>,
    view_dir: vec3<f32>,
};

fn project_coin(v: BubbleVertex, inst: CoinTransform) -> CoinProjection {
    let thickness_mul = max(0.25, scene.coin_thickness / 0.15);
    let scale_vec = vec3<f32>(inst.squash_xy, thickness_mul);
    let local_p = v.position * scale_vec;
    let local_n = v.normal / scale_vec;

    let m = inst.rotation;
    let rot = mat3x3<f32>(m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8]);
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

    let norm_depth = clamp(0.5 - rot_p.z * 0.32, 0.02, 0.98);
    let ndc_z = inst.z_slice_base + norm_depth * inst.z_slice_width;

    return CoinProjection(
        vec4<f32>(screen_ndc(px), ndc_z, 1.0),
        rot_n,
        normalize(vec3<f32>(-rot_p.xy * 0.22, cam_dist - rot_p.z)),
    );
}
