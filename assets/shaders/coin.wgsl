@group(1) @binding(0)
var icon_array: texture_2d_array<f32>;

@group(1) @binding(1)
var icon_sampler: sampler;

struct BubbleVertex {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) part_id: f32,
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

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let clamped = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = clamped * 12.92;
    let high = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(low, high, clamped > vec3<f32>(0.0031308));
}

struct CoinTransform {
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
};

struct CoinProjection {
    position: vec4<f32>,
    world_normal: vec3<f32>,
    view_dir: vec3<f32>,
};

fn project_coin(v: BubbleVertex, inst: CoinTransform) -> CoinProjection {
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

    let norm_depth = clamp(0.5 - rot_p.z * 0.32, 0.02, 0.98);
    let ndc_z = inst.z_slice_base + norm_depth * inst.z_slice_width;

    return CoinProjection(
        vec4<f32>(screen_ndc(px), ndc_z, 1.0),
        rot_n,
        normalize(vec3<f32>(-rot_p.xy * 0.22, cam_dist - rot_p.z)),
    );
}
