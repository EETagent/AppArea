// AppArea — Zero-Dependency PS Vita Settings UI Instanced SDF Shader
// Renders all Vita glass gradients, glossy list rows, beveled checkboxes, checkmarks,
// right-pointing disclosure triangles, curved back-orb arrows, and the iconic PS Vita
// Settings toolbox watermark in a single instanced draw call with per-instance clipping.

struct UiGlobals {
    viewport_px: vec2f,
    _pad0: vec2f,
};

struct UiRectInstance {
    rect_px: vec4f,       // x, y, width, height in physical pixels (top-left origin)
    clip_px: vec4f,       // min_x, min_y, max_x, max_y in physical pixels
    color_top: vec4f,     // sRGB (straight alpha)
    color_bottom: vec4f,  // sRGB (straight alpha)
    border_color: vec4f,  // sRGB (straight alpha)
    params: vec4f,        // x = corner_radius_px, y = border_width_px, z = soft_blur_px, w = shape_kind
};

@group(0) @binding(0) var<uniform> u_globals: UiGlobals;
@group(0) @binding(1) var<storage, read> u_rects: array<UiRectInstance>;

struct VsOut {
    @builtin(position) clip_pos: vec4f,
    @location(0) local_px: vec2f,
    @location(1) @interpolate(flat) half_size: vec2f,
    @location(2) @interpolate(flat) clip_bounds: vec4f,
    @location(3) @interpolate(flat) color_top: vec4f,
    @location(4) @interpolate(flat) color_bottom: vec4f,
    @location(5) @interpolate(flat) border_color: vec4f,
    @location(6) @interpolate(flat) params: vec4f,
    @location(7) uv_y: f32,
};

fn sd_triangle(p: vec2f, a: vec2f, b: vec2f, c: vec2f) -> f32 {
    let e0 = b - a;
    let e1 = c - b;
    let e2 = a - c;
    let v0 = p - a;
    let v1 = p - b;
    let v2 = p - c;

    let pq0 = v0 - e0 * saturate(dot(v0, e0) / dot(e0, e0));
    let pq1 = v1 - e1 * saturate(dot(v1, e1) / dot(e1, e1));
    let pq2 = v2 - e2 * saturate(dot(v2, e2) / dot(e2, e2));

    let s = sign(e0.x * e2.y - e0.y * e2.x);
    let d0 = vec2f(dot(pq0, pq0), s * (v0.x * e0.y - v0.y * e0.x));
    let d1 = vec2f(dot(pq1, pq1), s * (v1.x * e1.y - v1.y * e1.x));
    let d2 = vec2f(dot(pq2, pq2), s * (v2.x * e2.y - v2.y * e2.x));
    let dm = min(min(d0, d1), d2);
    return -sqrt(dm.x) * sign(dm.y);
}

fn sd_vita_checkmark(u: vec2f) -> f32 {
    // Iconic bold PS Vita checkmark sweeping up boldly past the top-right corner of the box
    let s1 = sd_segment(u, vec2f(-0.46, 0.02), vec2f(-0.10, 0.44));
    let s2 = sd_segment(u, vec2f(-0.10, 0.44), vec2f(0.74, -0.58));
    return min(s1, s2) - 0.145;
}

fn sd_vita_back_arrow(u: vec2f) -> f32 {
    // Compact crisp PS Vita bottom-left curved return arrow matching original Vita hardware
    let top_bar = sd_segment(u, vec2f(-0.16, -0.22), vec2f(0.18, -0.22));
    let bot_bar = sd_segment(u, vec2f(-0.08, 0.30), vec2f(0.18, 0.30));
    let arc_c = u - vec2f(0.18, 0.04);
    var arc_d = abs(length(arc_c) - 0.26);
    if (arc_c.x < 0.0) {
        arc_d = length(vec2f(arc_c.x, abs(arc_c.y) - 0.26));
    }
    let stem = min(min(top_bar, bot_bar), arc_d) - 0.11;

    // Crisp solid triangular left-pointing arrowhead
    let hp = u - vec2f(-0.30, -0.22);
    let head = sd_triangle(hp, vec2f(0.20, -0.30), vec2f(-0.28, 0.0), vec2f(0.20, 0.30));
    return min(stem, head);
}

fn symbol_distance(kind: i32, p: vec2f) -> f32 {
    if (kind == 1) { return sd_vita_checkmark(p); }
    if (kind == 2) {
        return sd_triangle(p, vec2f(-0.36, -0.44), vec2f(0.46, 0.0), vec2f(-0.36, 0.44));
    }
    return sd_vita_back_arrow(p);
}

fn sd_vita_toolbox(u: vec2f) -> f32 {
    // Authentic PS Vita Settings translucent matte toolbox silhouette watermark
    let handle_outer = sd_round_box(u - vec2f(0.0, -0.58), vec2f(0.42, 0.34), 0.24);
    let handle_inner = sd_round_box(u - vec2f(0.0, -0.50), vec2f(0.20, 0.19), 0.10);
    let handle = max(handle_outer, -handle_inner);

    let lid = sd_round_box(u - vec2f(0.0, -0.15), vec2f(0.92, 0.25), 0.16);
    let body = sd_round_box(u - vec2f(0.0, 0.56), vec2f(0.92, 0.40), 0.14);

    // Clean horizontal middle gap with recessed latch cutouts matching PS Vita Settings icon
    let seam_cut = sd_round_box(u - vec2f(0.0, 0.12), vec2f(0.98, 0.085), 0.01);
    let clasp_l = sd_round_box(u - vec2f(-0.44, 0.12), vec2f(0.11, 0.115), 0.035);
    let clasp_r = sd_round_box(u - vec2f(0.44, 0.12), vec2f(0.11, 0.115), 0.035);

    let shell = min(handle, min(lid, body));
    let split = max(shell, -seam_cut);
    return min(split, min(clasp_l, clasp_r));
}

// Convert the stops before interpolation, once per vertex instead of per fragment.
fn ui_color(c: vec4f) -> vec4f {
    return vec4f(target_rgb(c.rgb), c.a);
}

@vertex
fn vs_main(
    @builtin(vertex_index) vid: u32,
    @builtin(instance_index) iid: u32,
) -> VsOut {
    let inst = u_rects[iid];

    let corner = vec2f(f32(vid & 1u), f32(vid >> 1u));

    let pad = max(2.0, inst.params.z);
    let origin = inst.rect_px.xy;
    let sz = inst.rect_px.zw;
    let center = origin + sz * 0.5;
    let pos_px = origin - pad + corner * (sz + pad * 2.0);

    let vp = max(u_globals.viewport_px, vec2f(1.0, 1.0));
    let ndc = vec2f(
        (pos_px.x / vp.x) * 2.0 - 1.0,
        1.0 - (pos_px.y / vp.y) * 2.0,
    );

    var out: VsOut;
    out.clip_pos = vec4f(ndc, 0.0, 1.0);
    out.local_px = pos_px - center;
    out.half_size = sz * 0.5;
    out.clip_bounds = inst.clip_px;
    out.color_top = ui_color(inst.color_top);
    out.color_bottom = ui_color(inst.color_bottom);
    out.border_color = ui_color(inst.border_color);
    out.params = inst.params;
    out.uv_y = saturate((pos_px.y - origin.y) / max(sz.y, 1.0));
    return out;
}

fn masked_color(rgb: vec3f, a: f32) -> vec4f {
    if (a <= 0.001) { discard; }
    return vec4f(rgb * a, a);
}

@fragment
fn fs_main(v: VsOut) -> @location(0) vec4f {
    if (v.clip_pos.x < v.clip_bounds.x || v.clip_pos.x > v.clip_bounds.z
        || v.clip_pos.y < v.clip_bounds.y || v.clip_pos.y > v.clip_bounds.w)
    {
        discard;
    }

    let shape_kind = i32(v.params.w);
    let fill_col = mix(v.color_top, v.color_bottom, v.uv_y);
    let min_half = max(min(v.half_size.x, v.half_size.y), 1.0);

    // Special SDF vector shapes (1=checkmark, 2=disclosure triangle, 3=back arrow, 4=toolbox watermark)
    if (shape_kind >= 1) {
        let u = v.local_px / max(v.half_size, vec2f(1.0, 1.0));
        let aa_u = 1.15 / min_half;

        if (shape_kind <= 3) {
            // xy = shadow offset, zw = signed antialiasing widths.
            var shadow = vec4f(0.0, 0.06, -1.5, 2.0);
            if (shape_kind == 1) { shadow = vec4f(0.02, 0.08, -1.8, 2.2); }
            if (shape_kind == 2) { shadow = vec4f(0.0, 0.08, -1.6, 2.0); }
            let d_fg = symbol_distance(shape_kind, u);
            let d_sh = symbol_distance(shape_kind, u - shadow.xy);
            let fg_cov = 1.0 - smoothstep(-aa_u, aa_u, d_fg);
            let sh_cov = 1.0 - smoothstep(aa_u * shadow.z, aa_u * shadow.w, d_sh);
            let fg_a = fill_col.a * fg_cov;
            let sh_a = v.border_color.a * sh_cov * (1.0 - fg_cov);
            let out_a = fg_a + sh_a;
            if (out_a <= 0.001) {
                discard;
            }
            return vec4f(fill_col.rgb * fg_a + v.border_color.rgb * sh_a, out_a);
        }

        if (shape_kind == 4) {
            // Iconic PS Vita Settings soft matte translucent toolbox watermark (no harsh stroke!)
            let d = sd_vita_toolbox(u);
            let fill_cov = 1.0 - smoothstep(-aa_u * 1.4, aa_u * 1.4, d);
            // Soft bottom fade so the watermark blends seamlessly into the neon lower glow
            let v_fade = mix(1.0, 0.65, saturate(v.uv_y));
            let a = fill_col.a * fill_cov * v_fade;
            return masked_color(fill_col.rgb, a);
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
            let grad_t = saturate(0.42 - u.y * 0.52 - u.x * 0.14);
            var col = mix(v.color_bottom.rgb, v.color_top.rgb, grad_t);
            // Smooth broad upper-dome curved glossy specular highlight (exact HENkaku Back orb!)
            let spec_pos = (u - vec2f(-0.04, -0.36)) * vec2f(1.05, 1.75);
            let spec_dome = (1.0 - smoothstep(0.42, 0.96, length(spec_pos)))
                * (1.0 - smoothstep(-0.72, 0.15, u.y))
                * (0.45 + 0.55 * dome_z);
            col = mix(col, target_linear(vec3f(0.90, 1.0, 0.92)), spec_dome * v.params.y);
            // Very soft feathered inner-edge glow (subtle jelly rim, never a sharp white stroke)
            let soft_rim = smoothstep(0.76, 0.96, r) * (1.0 - smoothstep(-0.65, 0.35, u.y));
            col = mix(col, v.border_color.rgb, soft_rim * v.border_color.a);
            let a = v.color_top.a * orb_cov;
            return vec4f(col * a, a);
        }

        if (shape_kind == 6) {
            // Horizontally feathered PS Vita glass bar / hairline
            // Smoothly tapers alpha to 0 at left and right ends so dividers and row sheens
            // never create harsh vertical cutoffs across the 3D rotated parent menu!
            let uv_x = saturate((v.local_px.x + v.half_size.x) / max(v.half_size.x * 2.0, 1.0));
            let feather_l = max(0.001, v.params.x);
            let feather_r = max(0.001, v.params.y);
            let h_fade = smoothstep(0.0, feather_l, uv_x) * (1.0 - smoothstep(1.0 - feather_r, 1.0, uv_x));
            let a = fill_col.a * h_fade;
            return masked_color(fill_col.rgb, a);
        }

        // shape_kind == 7: Iconic PS Vita Settings circular white medallion with 45° NE wrench cutout
        let d_circle = length(u) - 0.90;
        let dir_ne = vec2f(0.70710678, -0.70710678);
        let dir_perp = vec2f(0.70710678, 0.70710678);
        let rx = dot(u, dir_ne);
        let ry = dot(u, dir_perp);
        let r_pt = vec2f(rx, ry);
        let w_shaft = sd_segment(r_pt, vec2f(-0.56, 0.0), vec2f(0.22, 0.0)) - 0.145;
        let w_head = max(
            length(r_pt - vec2f(0.36, 0.0)) - 0.31,
            -sd_round_box(r_pt - vec2f(0.56, 0.0), vec2f(0.24, 0.135), 0.03),
        );
        let d_wrench = min(w_shaft, w_head);
        let d_medallion = max(d_circle, -d_wrench);

        let d_sh = length(u - vec2f(0.02, 0.08)) - 0.90;
        let fg_cov = 1.0 - smoothstep(-aa_u, aa_u, d_medallion);
        let sh_cov = (1.0 - smoothstep(-aa_u * 1.6, aa_u * 2.4, d_sh)) * (1.0 - fg_cov);
        let fg_a = fill_col.a * fg_cov;
        let sh_a = v.border_color.a * sh_cov;
        let out_rgb = fill_col.rgb * fg_a + v.border_color.rgb * sh_a;
        let out_a = fg_a + sh_a;
        if (out_a <= 0.001) {
            discard;
        }
        return vec4f(out_rgb, out_a);
    }

    // shape_kind == 0: Crisp anti-aliased rounded rectangle / glow
    let border_w = v.params.y;
    let soft_blur = v.params.z;

    let dist = sd_round_box(v.local_px, v.half_size, v.params.x);

    // Soft outer shadow / glow mode
    if (soft_blur > 0.5) {
        let glow_cov = 1.0 - smoothstep(-soft_blur * 0.35, soft_blur, dist);
        let a = fill_col.a * glow_cov * glow_cov;
        return masked_color(fill_col.rgb, a);
    }

    let aa = 0.75;
    let outer_cov = 1.0 - smoothstep(-aa, aa, dist);
    if (outer_cov <= 0.001) {
        discard;
    }

    if (border_w > 0.05 && v.border_color.a > 0.001) {
        let inner_cov = 1.0 - smoothstep(-aa, aa, dist + border_w);
        let fill_a = fill_col.a * inner_cov;
        let border_band = saturate(outer_cov - inner_cov);
        let border_a = v.border_color.a * border_band;

        let out_rgb = v.border_color.rgb * border_a + fill_col.rgb * fill_a * (1.0 - border_a);
        let out_a = border_a + fill_a * (1.0 - border_a);
        return vec4f(out_rgb, out_a);
    }

    let a = fill_col.a * outer_cov;
    return vec4f(fill_col.rgb * a, a);
}
