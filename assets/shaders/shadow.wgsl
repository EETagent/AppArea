// Instanced Analytical Soft Elliptical Drop Shadows (1 draw call)

struct ShadowInstance {
    center_px: vec2f,
    radius_px: f32,
    opacity: f32,
    softness: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
};

@group(0) @binding(1)
var<storage, read> instances: array<ShadowInstance>;

const SHADOW_EXTENT = 2.15;

struct ShadowOut {
    @builtin(position) position: vec4f,
    @location(0) local_pos: vec2f,
    @location(1) @interpolate(flat) opacity: f32,
    @location(2) @interpolate(flat) softness: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> ShadowOut {
    let inst = instances[iid];
    let local = (quad_uv(vid) * 2.0 - 1.0) * SHADOW_EXTENT;
    let px = inst.center_px + local * inst.radius_px;
    return ShadowOut(vec4f(screen_ndc(px), 0.985, 1.0), local, inst.opacity, max(0.35, inst.softness));
}

@fragment
fn fs_main(in: ShadowOut) -> @location(0) vec4f {
    let r = length(in.local_pos);
    if (r >= SHADOW_EXTENT) {
        discard;
    }

    let core = exp(-pow(r / (0.64 * in.softness), 2.35));
    let penumbra = exp(-pow(r / (0.94 * in.softness), 2.05)) * 0.38;
    let window = 1.0 - smoothstep(1.15, SHADOW_EXTENT, r);
    let a = clamp((core * 0.76 + penumbra) * window * in.opacity, 0.0, 0.90);

    let shadow_col = vec3f(0.01, 0.025, 0.06);
    return output_color(shadow_col, a);
}
