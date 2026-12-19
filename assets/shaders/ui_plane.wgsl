// AppArea — Authentic PS Vita Settings 3D Perspective Parent-Menu Plane Shader
// Renders the offscreen parent Settings menu onto a true 3D Y-rotated perspective quad
// hinged on the left edge, receding smoothly into depth exactly like PS Vita firmware.

struct ParentPlaneUniforms {
    mvp: mat4x4<f32>,
    fade_params: vec4<f32>, // x = base_alpha, y = fade_start_u, z = fade_end_u, w = unused
};

@group(0) @binding(0) var<uniform> u_plane: ParentPlaneUniforms;
@group(0) @binding(1) var t_parent: texture_2d<f32>;
@group(0) @binding(2) var s_parent: sampler;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var uv = vec2<f32>(0.0, 0.0);
    switch (vid) {
        case 0u: { uv = vec2<f32>(0.0, 0.0); }
        case 1u: { uv = vec2<f32>(1.0, 0.0); }
        case 2u: { uv = vec2<f32>(0.0, 1.0); }
        case 3u: { uv = vec2<f32>(1.0, 0.0); }
        case 4u: { uv = vec2<f32>(1.0, 1.0); }
        default: { uv = vec2<f32>(0.0, 1.0); }
    }

    // Plane lies in local XY [0..1] x [-0.5..0.5], hinged along the left edge x = 0.0
    // and rotated into depth (+Z/-Z) by `u_plane.mvp`.
    let local_pos = vec4<f32>(uv.x, 0.5 - uv.y, 0.0, 1.0);
    var out: VsOut;
    out.clip_pos = u_plane.mvp * local_pos;
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(v: VsOut) -> @location(0) vec4<f32> {
    let sample_col = textureSample(t_parent, s_parent, v.uv);
    // Smooth PS Vita depth fade from left edge receding behind the active sub-page
    let depth_fade = 1.0 - smoothstep(u_plane.fade_params.y, u_plane.fade_params.z, v.uv.x);
    // Soft vertical edge vignette so top/bottom of rotated plane blend naturally
    let v_edge = smoothstep(0.0, 0.06, v.uv.y) * (1.0 - smoothstep(0.94, 1.0, v.uv.y));
    let k = u_plane.fade_params.x * depth_fade * v_edge;
    // `t_parent` already holds premultiplied alpha output from our UI + glyphon pass
    let out_col = sample_col * k;
    if (out_col.a <= 0.002) {
        discard;
    }
    return out_col;
}
