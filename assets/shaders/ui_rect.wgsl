// AppArea — Zero-Dependency PS Vita Settings UI Instanced SDF Shader
// Renders all Vita glass gradients, glossy list rows, beveled checkboxes, checkmarks,
// right-pointing disclosure triangles, curved back-orb arrows, and the iconic PS Vita
// Settings toolbox watermark in a single instanced draw call with per-instance clipping.

struct UiGlobals {
    viewport_px: vec2<f32>,
    _pad0: vec2<f32>,
};

struct UiRectInstance {
    rect_px: vec4<f32>,       // x, y, width, height in physical pixels (top-left origin)
    clip_px: vec4<f32>,       // min_x, min_y, max_x, max_y in physical pixels
    color_top: vec4<f32>,     // linear RGBA (straight alpha)
    color_bottom: vec4<f32>,  // linear RGBA (straight alpha)
    border_color: vec4<f32>,  // linear RGBA (straight alpha)
    params: vec4<f32>,        // x = corner_radius_px, y = border_width_px, z = soft_blur_px, w = shape_kind
};

@group(0) @binding(0) var<uniform> u_globals: UiGlobals;
@group(0) @binding(1) var<storage, read> u_rects: array<UiRectInstance>;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) pos_px: vec2<f32>,
    @location(1) local_px: vec2<f32>,
    @location(2) half_size: vec2<f32>,
    @location(3) clip_bounds: vec4<f32>,
    @location(4) color_top: vec4<f32>,
    @location(5) color_bottom: vec4<f32>,
    @location(6) border_color: vec4<f32>,
    @location(7) params: vec4<f32>,
    @location(8) uv_y: f32,
};

fn sd_round_box(p: vec2<f32>, half_sz: vec2<f32>, r_in: f32) -> f32 {
    let r = min(r_in, min(half_sz.x, half_sz.y));
    let q = abs(p) - (half_sz - vec2<f32>(r, r));
    return length(max(q, vec2<f32>(0.0, 0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let denom = max(dot(ba, ba), 1e-6);
    let h = clamp(dot(pa, ba) / denom, 0.0, 1.0);
    return length(pa - ba * h);
}

fn sd_right_triangle(p: vec2<f32>) -> f32 {
    // Sleek elongated PS Vita right-pointing disclosure triangle
    let a = vec2<f32>(-0.36, -0.44);
    let b = vec2<f32>(0.46, 0.0);
    let c = vec2<f32>(-0.36, 0.44);

    let e0 = b - a;
    let e1 = c - b;
    let e2 = a - c;

    let v0 = p - a;
    let v1 = p - b;
    let v2 = p - c;

    let pq0 = v0 - e0 * clamp(dot(v0, e0) / dot(e0, e0), 0.0, 1.0);
    let pq1 = v1 - e1 * clamp(dot(v1, e1) / dot(e1, e1), 0.0, 1.0);
    let pq2 = v2 - e2 * clamp(dot(v2, e2) / dot(e2, e2), 0.0, 1.0);

    let s = sign(e0.x * e2.y - e0.y * e2.x);
    let d0 = vec2<f32>(dot(pq0, pq0), s * (v0.x * e0.y - v0.y * e0.x));
    let d1 = vec2<f32>(dot(pq1, pq1), s * (v1.x * e1.y - v1.y * e1.x));
    let d2 = vec2<f32>(dot(pq2, pq2), s * (v2.x * e2.y - v2.y * e2.x));
    let dm = min(min(d0, d1), d2);
    return -sqrt(dm.x) * sign(dm.y);
}

fn sd_vita_checkmark(u: vec2<f32>) -> f32 {
    // Iconic bold PS Vita checkmark sweeping up boldly past the top-right corner of the box
    let s1 = sd_segment(u, vec2<f32>(-0.46, 0.02), vec2<f32>(-0.10, 0.44));
    let s2 = sd_segment(u, vec2<f32>(-0.10, 0.44), vec2<f32>(0.74, -0.58));
    return min(s1, s2) - 0.145;
}

fn sd_vita_back_arrow(u: vec2<f32>) -> f32 {
    // Compact crisp PS Vita bottom-left curved return arrow matching original Vita hardware
    let top_bar = sd_segment(u, vec2<f32>(-0.16, -0.22), vec2<f32>(0.18, -0.22));
    let bot_bar = sd_segment(u, vec2<f32>(-0.08, 0.30), vec2<f32>(0.18, 0.30));
    let arc_c = u - vec2<f32>(0.18, 0.04);
    var arc_d = abs(length(arc_c) - 0.26);
    if (arc_c.x < 0.0) {
        arc_d = min(length(u - vec2<f32>(0.18, -0.22)), length(u - vec2<f32>(0.18, 0.30)));
    }
    let stem = min(min(top_bar, bot_bar), arc_d) - 0.11;

    // Crisp solid triangular left-pointing arrowhead
    let hp = u - vec2<f32>(-0.30, -0.22);
    let a = vec2<f32>(0.20, -0.30);
    let b = vec2<f32>(-0.28, 0.0);
    let c = vec2<f32>(0.20, 0.30);
    let e0 = b - a;
    let e1 = c - b;
    let e2 = a - c;
    let v0 = hp - a;
    let v1 = hp - b;
    let v2 = hp - c;
    let pq0 = v0 - e0 * clamp(dot(v0, e0) / dot(e0, e0), 0.0, 1.0);
    let pq1 = v1 - e1 * clamp(dot(v1, e1) / dot(e1, e1), 0.0, 1.0);
    let pq2 = v2 - e2 * clamp(dot(v2, e2) / dot(e2, e2), 0.0, 1.0);
    let s = sign(e0.x * e2.y - e0.y * e2.x);
    let d0 = vec2<f32>(dot(pq0, pq0), s * (v0.x * e0.y - v0.y * e0.x));
    let d1 = vec2<f32>(dot(pq1, pq1), s * (v1.x * e1.y - v1.y * e1.x));
    let d2 = vec2<f32>(dot(pq2, pq2), s * (v2.x * e2.y - v2.y * e2.x));
    let dm = min(min(d0, d1), d2);
    let head = -sqrt(dm.x) * sign(dm.y);

    return min(stem, head);
}

fn sd_vita_toolbox(u: vec2<f32>) -> f32 {
    // Authentic PS Vita Settings translucent matte toolbox silhouette watermark
    let handle_outer = sd_round_box(u - vec2<f32>(0.0, -0.58), vec2<f32>(0.42, 0.34), 0.24);
    let handle_inner = sd_round_box(u - vec2<f32>(0.0, -0.50), vec2<f32>(0.20, 0.19), 0.10);
    let handle = max(handle_outer, -handle_inner);

    let lid = sd_round_box(u - vec2<f32>(0.0, -0.15), vec2<f32>(0.92, 0.25), 0.16);
    let body = sd_round_box(u - vec2<f32>(0.0, 0.56), vec2<f32>(0.92, 0.40), 0.14);

    // Clean horizontal middle gap with recessed latch cutouts matching PS Vita Settings icon
    let seam_cut = sd_round_box(u - vec2<f32>(0.0, 0.12), vec2<f32>(0.98, 0.085), 0.01);
    let clasp_l = sd_round_box(u - vec2<f32>(-0.44, 0.12), vec2<f32>(0.11, 0.115), 0.035);
    let clasp_r = sd_round_box(u - vec2<f32>(0.44, 0.12), vec2<f32>(0.11, 0.115), 0.035);

    let shell = min(handle, min(lid, body));
    let split = max(shell, -seam_cut);
    return min(split, min(clasp_l, clasp_r));
}

@vertex
fn vs_main(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> VsOut {
    let inst = u_rects[iid];

    var corner = vec2<f32>(0.0, 0.0);
    switch (vid) {
        case 0u: { corner = vec2<f32>(0.0, 0.0); }
        case 1u: { corner = vec2<f32>(1.0, 0.0); }
        case 2u: { corner = vec2<f32>(0.0, 1.0); }
        case 3u: { corner = vec2<f32>(1.0, 0.0); }
        case 4u: { corner = vec2<f32>(1.0, 1.0); }
        default: { corner = vec2<f32>(0.0, 1.0); }
    }

    let pad = max(2.0, inst.params.z);
    let origin = inst.rect_px.xy;
    let sz = inst.rect_px.zw;
    let center = origin + sz * 0.5;
    let expanded_origin = origin - vec2<f32>(pad, pad);
    let expanded_sz = sz + vec2<f32>(pad * 2.0, pad * 2.0);
    let pos_px = expanded_origin + corner * expanded_sz;

    let vp = max(u_globals.viewport_px, vec2<f32>(1.0, 1.0));
    let ndc = vec2<f32>(
        (pos_px.x / vp.x) * 2.0 - 1.0,
        1.0 - (pos_px.y / vp.y) * 2.0,
    );

    var out: VsOut;
    out.clip_pos = vec4<f32>(ndc, 0.0, 1.0);
    out.pos_px = pos_px;
    out.local_px = pos_px - center;
    out.half_size = sz * 0.5;
    out.clip_bounds = inst.clip_px;
    out.color_top = inst.color_top;
    out.color_bottom = inst.color_bottom;
    out.border_color = inst.border_color;
    out.params = inst.params;
    out.uv_y = clamp((pos_px.y - origin.y) / max(sz.y, 1.0), 0.0, 1.0);
    return out;
}

@fragment
fn fs_main(v: VsOut) -> @location(0) vec4<f32> {
    if (v.pos_px.x < v.clip_bounds.x || v.pos_px.x > v.clip_bounds.z
        || v.pos_px.y < v.clip_bounds.y || v.pos_px.y > v.clip_bounds.w)
    {
        discard;
    }

    let shape_kind = i32(round(v.params.w));
    let fill_col = mix(v.color_top, v.color_bottom, v.uv_y);
    let min_half = max(min(v.half_size.x, v.half_size.y), 1.0);

    // Special SDF vector shapes (1=checkmark, 2=disclosure triangle, 3=back arrow, 4=toolbox watermark)
    if (shape_kind >= 1) {
        let u = v.local_px / max(v.half_size, vec2<f32>(1.0, 1.0));
        let aa_u = 1.15 / min_half;

        if (shape_kind == 1) {
            let d_fg = sd_vita_checkmark(u);
            let d_sh = sd_vita_checkmark(u - vec2<f32>(0.02, 0.08));
            let fg_cov = 1.0 - smoothstep(-aa_u, aa_u, d_fg);
            let sh_cov = 1.0 - smoothstep(-aa_u * 1.8, aa_u * 2.2, d_sh);
            let fg_a = fill_col.a * fg_cov;
            let sh_a = v.border_color.a * sh_cov * (1.0 - fg_cov);
            let out_rgb = fill_col.rgb * fg_a + v.border_color.rgb * sh_a;
            let out_a = fg_a + sh_a;
            if (out_a <= 0.001) {
                discard;
            }
            return vec4<f32>(out_rgb, out_a);
        }

        if (shape_kind == 2) {
            let d_fg = sd_right_triangle(u);
            let d_sh = sd_right_triangle(u - vec2<f32>(0.0, 0.08));
            let fg_cov = 1.0 - smoothstep(-aa_u, aa_u, d_fg);
            let sh_cov = 1.0 - smoothstep(-aa_u * 1.6, aa_u * 2.0, d_sh);
            let fg_a = fill_col.a * fg_cov;
            let sh_a = v.border_color.a * sh_cov * (1.0 - fg_cov);
            let out_rgb = fill_col.rgb * fg_a + v.border_color.rgb * sh_a;
            let out_a = fg_a + sh_a;
            if (out_a <= 0.001) {
                discard;
            }
            return vec4<f32>(out_rgb, out_a);
        }

        if (shape_kind == 3) {
            let d_fg = sd_vita_back_arrow(u);
            let d_sh = sd_vita_back_arrow(u - vec2<f32>(0.0, 0.06));
            let fg_cov = 1.0 - smoothstep(-aa_u, aa_u, d_fg);
            let sh_cov = 1.0 - smoothstep(-aa_u * 1.5, aa_u * 2.0, d_sh);
            let fg_a = fill_col.a * fg_cov;
            let sh_a = v.border_color.a * sh_cov * (1.0 - fg_cov);
            let out_rgb = fill_col.rgb * fg_a + v.border_color.rgb * sh_a;
            let out_a = fg_a + sh_a;
            if (out_a <= 0.001) {
                discard;
            }
            return vec4<f32>(out_rgb, out_a);
        }

        if (shape_kind == 4) {
            // Iconic PS Vita Settings soft matte translucent toolbox watermark (no harsh stroke!)
            let d = sd_vita_toolbox(u);
            let fill_cov = 1.0 - smoothstep(-aa_u * 1.4, aa_u * 1.4, d);
            // Soft bottom fade so the watermark blends seamlessly into the neon lower glow
            let v_fade = mix(1.0, 0.65, clamp(v.uv_y, 0.0, 1.0));
            let a = fill_col.a * fill_cov * v_fade;
            if (a <= 0.001) {
                discard;
            }
            return vec4<f32>(fill_col.rgb * a, a);
        }

        if (shape_kind == 5) {
            // Authentic PS Vita bottom-left corner Back dome:
            // Soft glossy jelly emerald sphere (NO harsh thin white ring stroke!),
            // or glossy dark obsidian-charcoal sphere when pressed.
            let r = length(u);
            let orb_cov = 1.0 - smoothstep(0.955, 1.0, r);
            if (orb_cov <= 0.001) {
                discard;
            }
            let dome_z = sqrt(max(0.0, 1.0 - r * r));
            let grad_t = clamp(0.42 - u.y * 0.52 - u.x * 0.14, 0.0, 1.0);
            var col = mix(v.color_bottom.rgb, v.color_top.rgb, grad_t);
            // Smooth broad upper-dome curved glossy specular highlight (exact HENkaku Back orb!)
            let spec_pos = (u - vec2<f32>(-0.04, -0.36)) * vec2<f32>(1.05, 1.75);
            let spec_dome = (1.0 - smoothstep(0.42, 0.96, length(spec_pos)))
                * smoothstep(0.15, -0.72, u.y)
                * (0.45 + 0.55 * dome_z);
            col = mix(col, vec3<f32>(0.90, 1.0, 0.92), spec_dome * v.params.y);
            // Very soft feathered inner-edge glow (subtle jelly rim, never a sharp white stroke)
            let soft_rim = smoothstep(0.76, 0.96, r) * smoothstep(0.35, -0.65, u.y);
            col = mix(col, v.border_color.rgb, soft_rim * v.border_color.a);
            let a = v.color_top.a * orb_cov;
            return vec4<f32>(col * a, a);
        }

        if (shape_kind == 6) {
            // Horizontally feathered PS Vita glass bar / hairline
            // Smoothly tapers alpha to 0 at left and right ends so dividers and row sheens
            // never create harsh vertical cutoffs across the 3D rotated parent menu!
            let uv_x = clamp((v.local_px.x + v.half_size.x) / max(v.half_size.x * 2.0, 1.0), 0.0, 1.0);
            let feather_l = max(0.001, v.params.x);
            let feather_r = max(0.001, v.params.y);
            let h_fade = smoothstep(0.0, feather_l, uv_x) * smoothstep(1.0, 1.0 - feather_r, uv_x);
            let a = fill_col.a * h_fade;
            if (a <= 0.001) {
                discard;
            }
            return vec4<f32>(fill_col.rgb * a, a);
        }

        // shape_kind == 7: Iconic PS Vita Settings circular white medallion with 45° NE wrench cutout
        let d_circle = length(u) - 0.90;
        let dir_ne = vec2<f32>(0.70710678, -0.70710678);
        let dir_perp = vec2<f32>(0.70710678, 0.70710678);
        let rx = dot(u, dir_ne);
        let ry = dot(u, dir_perp);
        let r_pt = vec2<f32>(rx, ry);
        let w_shaft = sd_segment(r_pt, vec2<f32>(-0.56, 0.0), vec2<f32>(0.22, 0.0)) - 0.145;
        let w_head = max(
            length(r_pt - vec2<f32>(0.36, 0.0)) - 0.31,
            -sd_round_box(r_pt - vec2<f32>(0.56, 0.0), vec2<f32>(0.24, 0.135), 0.03),
        );
        let d_wrench = min(w_shaft, w_head);
        let d_medallion = max(d_circle, -d_wrench);

        let d_sh = length(u - vec2<f32>(0.02, 0.08)) - 0.90;
        let fg_cov = 1.0 - smoothstep(-aa_u, aa_u, d_medallion);
        let sh_cov = (1.0 - smoothstep(-aa_u * 1.6, aa_u * 2.4, d_sh)) * (1.0 - fg_cov);
        let fg_a = fill_col.a * fg_cov;
        let sh_a = v.border_color.a * sh_cov;
        let out_rgb = fill_col.rgb * fg_a + v.border_color.rgb * sh_a;
        let out_a = fg_a + sh_a;
        if (out_a <= 0.001) {
            discard;
        }
        return vec4<f32>(out_rgb, out_a);
    }

    // shape_kind == 0: Crisp anti-aliased rounded rectangle / glow
    let corner_r = min(v.params.x, min(v.half_size.x, v.half_size.y));
    let border_w = v.params.y;
    let soft_blur = v.params.z;

    let dist = sd_round_box(v.local_px, v.half_size, corner_r);

    // Soft outer shadow / glow mode
    if (soft_blur > 0.5) {
        let glow_cov = 1.0 - smoothstep(-soft_blur * 0.35, soft_blur, dist);
        let a = fill_col.a * glow_cov * glow_cov;
        if (a <= 0.001) {
            discard;
        }
        return vec4<f32>(fill_col.rgb * a, a);
    }

    let aa = 0.75;
    let outer_cov = 1.0 - smoothstep(-aa, aa, dist);
    if (outer_cov <= 0.001) {
        discard;
    }

    if (border_w > 0.05 && v.border_color.a > 0.001) {
        let inner_cov = 1.0 - smoothstep(-aa, aa, dist + border_w);
        let fill_a = fill_col.a * inner_cov;
        let border_band = clamp(outer_cov - inner_cov, 0.0, 1.0);
        let border_a = v.border_color.a * border_band;

        let out_rgb = v.border_color.rgb * border_a + fill_col.rgb * fill_a * (1.0 - border_a);
        let out_a = border_a + fill_a * (1.0 - border_a);
        return vec4<f32>(out_rgb, out_a);
    }

    let a = fill_col.a * outer_cov;
    return vec4<f32>(fill_col.rgb * a, a);
}
