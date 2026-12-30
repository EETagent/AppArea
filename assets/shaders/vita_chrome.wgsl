// Unified Instanced Analytical SDF PS Vita LiveArea Chrome Shader (1 draw call per layer)
// Renders:
//   kind 0: Opened Folder glossy dark translucent title bar pill ("Favorites")
//   kind 1: Inline text-editing blinking caret
//   kind 2: Edit Mode home page translucent rounded-rectangle glass border frame
//   kind 3: Edit Mode white 3D circular '...' options badge with drop shadow
//   kind 4: Bottom-left glossy dark charcoal circular Back button with white curved U-turn arrow
//   kind 5: Edit Mode wallpaper/theme settings mini-icon inside bottom-right of page frame
//   kind 6: Edit Mode glossy white circular '+' new-folder tab button outside bottom-right
//   kind 7: Drag-to-stack crystal folder preview halo enveloping a target app
//   kind 8: PS Vita frosted translucent '...' popup menu card
//   kind 9: Popup menu hovered row sky-blue glass highlight pill
//   kind 10: Quick Search magnifying glass icon (crystal white SDF)
//   kind 11: Quick Search circular pearl-glass '×' clear button

struct ChromeInstance {
    rect_px: vec4f,  // x, y (top-left), w, h in logical points
    params: vec4f,   // x: corner_r, y: hover (0..1), z: active/editing (0..1), w: extra
    alpha: f32,
    kind: u32,
    _pad0: u32,
    _pad1: u32,
};

@group(0) @binding(1)
var<storage, read> instances: array<ChromeInstance>;

struct ChromeOut {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) rect_size: vec2f,
    @location(2) @interpolate(flat) params: vec4f,
    @location(3) @interpolate(flat) alpha: f32,
    @location(4) @interpolate(flat) kind: u32,
};

fn sd_triangle_left(p: vec2f, tip: vec2f, half_h: f32, base_w: f32) -> f32 {
    // Left-pointing isosceles arrowhead with apex at `tip` and base at `tip.x + base_w`
    let q = vec2f(p.x - tip.x, abs(p.y - tip.y));
    let d_back = q.x - base_w;
    let slope_n = normalize(vec2f(-half_h, base_w));
    let d_side = dot(q, slope_n);
    let d_left = -q.x;
    return max(max(d_back, d_side), d_left);
}

fn sd_magnifier(p: vec2f) -> f32 {
    let lens = abs(length(p - vec2f(-0.14, -0.14)) - 0.42) - 0.105;
    let handle = sd_segment(p, vec2f(0.18, 0.18), vec2f(0.64, 0.64)) - 0.115;
    return min(lens, handle);
}

fn sd_folder_tab(p: vec2f) -> f32 {
    const R = 0.74;
    let beak = sd_triangle_left(p, vec2f(-R * 1.62, 0.0), R * 0.46, R * 1.05);
    return min(length(p) - R, beak);
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> ChromeOut {
    let inst = instances[iid];
    let uv = quad_uv(vid);
    let px = inst.rect_px.xy + uv * inst.rect_px.zw;
    return ChromeOut(vec4f(screen_ndc(px), 0.01, 1.0), uv, inst.rect_px.zw, inst.params, inst.alpha, inst.kind);
}

@fragment
fn fs_main(in: ChromeOut) -> @location(0) vec4f {
    if (in.alpha <= 0.001) {
        discard;
    }

    let size = max(in.rect_size, vec2f(1.0));
    let local_px = (in.uv - vec2f(0.5)) * size;
    let half_sz = size * 0.5;
    let p = in.uv * 2.0 - 1.0;
    let hover = in.params.y;

    var rgb = vec3f(1.0);
    var a = 0.0;

    if (in.kind == 0u) {
        let r_corner = in.params.x;
        let editing = in.params.z;
        let d = sd_round_box(local_px, half_sz - vec2f(1.5), r_corner);
        let fill_mask = 1.0 - smoothstep(-0.75, 0.75, d);
        let border_band = gaussian(d / 1.1);
        let outer_glow = gaussian(max(0.0, d) / 4.2) * (0.30 * editing + 0.12 * hover);

        // Theme-deep tinted translucent well with Sony's recessed dark top shadow + bright glossy bottom lip
        let deep_col = scene.theme_deep.rgb * 0.62;
        let tint_col = mix(scene.theme_tint.rgb, vec3f(0.85, 0.94, 1.0), 0.35);
        let top_recess = (1.0 - smoothstep(0.0, 0.24, in.uv.y)) * 0.42;
        let mid_gloss = (1.0 - smoothstep(0.16, 0.55, in.uv.y)) * 0.10;
        let bot_lip = smoothstep(0.76, 0.99, in.uv.y) * 0.22;
        let inner_col = saturate(deep_col * (1.0 - top_recess)
            + tint_col * (mid_gloss + bot_lip + hover * 0.10 + editing * 0.12));

        // Top rim is recessed dark-tinted, bottom rim catches crisp pale crystal light (exact Screenshot 2!)
        let rim_lit_col = mix(
            mix(scene.theme_tint.rgb, vec3f(0.86, 0.95, 1.0), 0.72),
            vec3f(0.96, 0.99, 1.0),
            saturate(hover * 0.45 + editing * 0.92),
        );
        let rim_dark_col = scene.theme_deep.rgb * 0.25;
        let border_col = mix(rim_dark_col, rim_lit_col, clamp(in.uv.y * 1.15 + editing * 0.75 + hover * 0.35, 0.15, 1.0));

        let fill_a = (0.56 + 0.12 * editing) * fill_mask;
        let border_a = (0.58 + 0.22 * hover + 0.36 * editing) * border_band;
        a = clamp(fill_a + border_a * (1.0 - fill_a * 0.30) + outer_glow, 0.0, 0.96);
        rgb = mix(inner_col, border_col, saturate(border_a * 0.92 + outer_glow));
    } else if (in.kind == 1u) {
        let d = sd_round_box(local_px, half_sz, min(half_sz.x, half_sz.y));
        a = 1.0 - smoothstep(-0.6, 0.6, d);
        rgb = vec3f(0.96, 0.99, 1.0);
    } else if (in.kind == 2u) {
        let r_corner = in.params.x;
        let d = sd_round_box(local_px, half_sz - vec2f(1.5), r_corner);
        let inside = 1.0 - smoothstep(-0.7, 0.7, d);
        let stroke = 1.0 - smoothstep(0.75, 1.65, abs(d));
        let soft_halo = gaussian(d / 2.6) * 0.16;
        let inner_frost = inside * 0.045;
        let top_bevel = (1.0 - smoothstep(0.0, 0.18, in.uv.y)) * stroke * 0.22;

        rgb = mix(scene.theme_tint.rgb, vec3f(0.92, 0.98, 1.0), 0.78 + top_bevel);
        a = clamp(stroke * 0.56 + soft_halo + inner_frost, 0.0, 0.76);
    } else if (in.kind == 3u) {
        // Quad is padded so badge radius occupies 0.72 of half-size, leaving room for crisp shadow
        let badge_r = 0.72;
        let d = length(p) / badge_r;

        // Soft drop shadow behind the white circle
        let d_sh = length(p - vec2f(0.04, 0.08)) / badge_r;
        let shadow_a = gaussian(max(0.0, d_sh - 0.55) / 0.38) * 0.42 * (1.0 - smoothstep(0.90, 1.38, d_sh));

        let body_mask = 1.0 - smoothstep(0.95, 1.03, d);

        // Glossy 3D pearl-white button shading
        let dome_grad = mix(vec3f(0.98, 0.99, 1.0), vec3f(0.80, 0.83, 0.87), saturate(p.y * 0.65 + 0.52));
        let spec_pos = (p - vec2f(-0.08, -0.34)) / vec2f(0.42, 0.24);
        let top_spec = exp(-dot(spec_pos, spec_pos) * 2.0) * 0.30;
        let rim_dark = smoothstep(0.84, 1.00, d) * 0.14;
        var btn_col = saturate(dome_grad + vec3f(1.0) * top_spec - vec3f(rim_dark));
        btn_col = mix(btn_col, vec3f(0.88, 0.96, 1.0), hover * 0.45);

        // Three crisp dark-charcoal horizontal dots ('• • •')
        let dx = min(abs(p.x), abs(abs(p.x) - 0.32));
        let dots_d = length(vec2f(dx, p.y)) - 0.095;
        let dots_mask = (1.0 - smoothstep(-0.025, 0.025, dots_d)) * body_mask;
        let dot_col = mix(vec3f(0.36, 0.39, 0.44), vec3f(0.10, 0.42, 0.85), hover);
        btn_col = mix(btn_col, dot_col, dots_mask);

        a = clamp(body_mask + shadow_a * (1.0 - body_mask), 0.0, 0.98);
        let premul = btn_col * body_mask + vec3f(0.02, 0.04, 0.10) * shadow_a * (1.0 - body_mask);
        rgb = premul / max(0.001, a);
    } else if (in.kind == 4u) {
        let d = length(p);

        let outer_shadow = gaussian(max(0.0, d - 0.92) / 0.10) * 0.42 * (1.0 - smoothstep(0.94, 1.06, d));
        let circle_mask = 1.0 - smoothstep(0.92, 0.955, d);

        // Glossy charcoal/slate dome shading (Screenshots 2 & 3!)
        let base_dark = mix(vec3f(0.24, 0.27, 0.32), vec3f(0.11, 0.13, 0.16), saturate(p.y * 0.55 + 0.55));
        let gloss_crescent = (1.0 - smoothstep(-0.78, 0.18, p.y))
            * (1.0 - smoothstep(0.30, 0.92, d))
            * (0.28 + 0.14 * hover);
        let rim_bevel = smoothstep(0.84, 0.93, d) * (1.0 - smoothstep(0.92, 0.96, d)) * (0.45 + 0.22 * hover);
        var btn_col = saturate(base_dark + vec3f(0.78, 0.84, 0.92) * gloss_crescent
            + vec3f(0.76, 0.82, 0.90) * rim_bevel + 0.08 * hover);

        // Crisp white PS Vita curved U-turn back arrow ('↩') placed cleanly in the visible top-right quadrant
        let ap = (p - vec2f(0.24, -0.22)) / 0.40;
        let stroke_w = 0.145;
        // Top horizontal shaft (x: -0.18 .. 0.24, y: -0.26)
        let d_top = sd_segment(ap, vec2f(-0.22, -0.26), vec2f(0.20, -0.26)) - stroke_w;
        // Right semicircular U-bend centered at (0.20, 0.02) with radius 0.28, right half (x >= 0.20)
        let u_rel = ap - vec2f(0.20, 0.02);
        let u_arc = select(
            length(vec2f(u_rel.x, abs(u_rel.y) - 0.28)),
            abs(length(u_rel) - 0.28),
            u_rel.x >= 0.0,
        ) - stroke_w;
        // Bottom horizontal return tail (x: -0.06 .. 0.20, y: +0.30)
        let d_bot = sd_segment(ap, vec2f(-0.08, 0.30), vec2f(0.20, 0.30)) - stroke_w;
        // Crisp left-pointing triangular arrowhead on the top shaft
        let d_head = sd_triangle_left(ap, vec2f(-0.66, -0.26), 0.34, 0.46);
        let arrow_d = min(min(d_top, u_arc), min(d_bot, d_head));
        let arrow_mask = (1.0 - smoothstep(-0.04, 0.04, arrow_d)) * circle_mask;

        // Subtle drop shadow under the white arrow for crisp Vita depth
        let arrow_sh_d = sd_segment(ap - vec2f(0.0, 0.05), vec2f(-0.42, -0.26), vec2f(0.20, -0.26)) - stroke_w;
        let arrow_sh = (1.0 - smoothstep(-0.08, 0.10, arrow_sh_d)) * 0.24 * (1.0 - arrow_mask);

        btn_col = btn_col * (1.0 - arrow_sh);
        btn_col = mix(btn_col, vec3f(0.97, 0.98, 1.0), arrow_mask);

        let body_a = 0.88 * circle_mask;
        a = clamp(body_a + outer_shadow * (1.0 - body_a), 0.0, 0.96);
        let premul = btn_col * body_a + vec3f(0.01, 0.02, 0.06) * outer_shadow * (1.0 - body_a);
        rgb = premul / max(0.001, a);
    } else if (in.kind == 5u) {
        let d = sd_round_box(local_px, half_sz - vec2f(2.0), 6.0);
        let inside = 1.0 - smoothstep(-0.7, 0.7, d);
        let border = 1.0 - smoothstep(1.0, 2.2, abs(d));

        // Miniature wavy landscape curve inside the frame
        let wave_y = 0.62 + 0.14 * sin((in.uv.x - 0.15) * 4.4);
        let wave_fill = smoothstep(wave_y - 0.04, wave_y + 0.04, in.uv.y) * inside;

        let bg_a = (0.16 + 0.16 * hover) * inside;
        let fg_a = saturate(border * 0.92 + wave_fill * 0.72);
        a = clamp(max(bg_a, fg_a), 0.0, 0.96);
        rgb = mix(scene.theme_tint.rgb * 0.7 + 0.3, vec3f(0.95, 0.98, 1.0),
                  saturate(border + wave_fill * 0.85 + hover * 0.25));
    } else if (in.kind == 6u) {
        // Quad is wider on the left to hold the signature PS Vita leftward pointer beak toward the page border!
        let aspect = size.x / size.y;
        let tab = vec2f(p.x * aspect - (aspect - 1.0) * 0.42, p.y);
        let d_shape = sd_folder_tab(tab);
        let d_sh = sd_folder_tab(tab - vec2f(0.04, 0.08));
        let shadow_a = gaussian(max(0.0, d_sh) / 0.24) * 0.36 * (1.0 - smoothstep(0.18, 0.42, d_sh));
        let body_mask = 1.0 - smoothstep(-0.028, 0.028, d_shape);

        let pearl = mix(vec3f(0.98, 0.99, 1.0), vec3f(0.84, 0.90, 0.96), saturate(tab.y * 0.65 + 0.5));
        var btn_col = mix(pearl, vec3f(0.88, 0.97, 1.0), hover * 0.45);

        // Crisp Vita sky-teal '+' cross centered inside the circular head
        let q = abs(tab);
        let plus = sd_round_box(vec2f(max(q.x, q.y), min(q.x, q.y)), vec2f(0.30, 0.088), 0.03);
        let plus_mask = (1.0 - smoothstep(-0.025, 0.025, plus)) * body_mask;
        let plus_col = mix(vec3f(0.22, 0.60, 0.85), vec3f(0.06, 0.44, 0.88), hover);
        btn_col = mix(btn_col, plus_col, plus_mask);

        a = clamp(body_mask + shadow_a * (1.0 - body_mask), 0.0, 0.98);
        let premul = btn_col * body_mask + vec3f(0.02, 0.05, 0.12) * shadow_a * (1.0 - body_mask);
        rgb = premul / max(0.001, a);
    } else if (in.kind == 7u) {
        let r = length(p);
        if (r > 1.0) {
            discard;
        }
        let glass_col = mix(scene.theme_tint.rgb, vec3f(0.84, 0.95, 1.0), 0.62);
        let inner_fill = 0.24 + pow(r, 2.4) * 0.38;
        let bright_rim = gaussian((r - 0.94) / 0.045) * 0.85;
        let top_sheen = (1.0 - smoothstep(-0.78, 0.10, p.y)) * (1.0 - smoothstep(0.45, 0.95, r)) * 0.32;
        rgb = saturate(glass_col + vec3f(1.0) * (bright_rim * 0.55 + top_sheen));
        a = clamp(inner_fill + bright_rim * 0.65, 0.0, 0.92);
    } else if (in.kind == 8u) {
        let pad = 12.0;
        let d = sd_round_box(local_px, half_sz - vec2f(pad), in.params.x);
        let body = 1.0 - smoothstep(-0.7, 0.7, d);
        let border = 1.0 - smoothstep(0.5, 1.5, abs(d));
        let shadow = gaussian(max(0.0, d - 0.5) / 7.5) * 0.42 * (1.0 - body);

        let card_grad = mix(vec3f(0.97, 0.985, 1.0), vec3f(0.90, 0.94, 0.98), in.uv.y);
        let card_col = mix(card_grad, vec3f(1.0), border * 0.65);
        let body_a = body * 0.95;
        a = clamp(body_a + shadow, 0.0, 0.98);
        let premul = card_col * body_a + vec3f(0.01, 0.03, 0.09) * shadow;
        rgb = premul / max(0.001, a);
    } else if (in.kind == 9u) {
        let d = sd_round_box(local_px, half_sz, in.params.x);
        let mask = 1.0 - smoothstep(-0.7, 0.7, d);
        let top_gloss = (1.0 - smoothstep(0.0, 0.65, in.uv.y)) * 0.16;
        rgb = saturate(vec3f(0.14, 0.52, 0.94) + vec3f(top_gloss));
        a = mask * 0.90;
    } else if (in.kind == 10u) {
        let icon_mask = 1.0 - smoothstep(-0.055, 0.055, sd_magnifier(p));
        let sh = (1.0 - smoothstep(-0.08, 0.14, sd_magnifier(p - vec2f(0.04, 0.08)))) * 0.34 * (1.0 - icon_mask);
        let fg = mix(scene.theme_tint.rgb, vec3f(0.96, 0.99, 1.0), 0.86);
        a = clamp(icon_mask * 0.92 + sh, 0.0, 0.96);
        let premul = fg * (icon_mask * 0.92) + vec3f(0.01, 0.03, 0.09) * sh;
        rgb = premul / max(0.001, a);
    } else if (in.kind == 11u) {
        let d_circ = length(p) - 0.84;
        let body = 1.0 - smoothstep(-0.05, 0.05, d_circ);
        let rim = gaussian(d_circ / 0.09) * (0.48 + 0.34 * hover);

        // Reflect both diagonals into the first quadrant.
        let d_x = sd_segment(abs(p), vec2f(0.0), vec2f(0.30)) - 0.095;
        let x_mask = (1.0 - smoothstep(-0.045, 0.045, d_x)) * body;

        let well = mix(scene.theme_tint.rgb, vec3f(0.88, 0.95, 1.0), 0.52 + 0.28 * hover);
        let fill_a = body * (0.24 + 0.24 * hover);
        let fg_a = clamp(fill_a + rim * (1.0 - fill_a * 0.35), 0.0, 0.94);
        a = clamp(max(fg_a, x_mask * 0.96), 0.0, 0.96);
        rgb = mix(well, vec3f(0.98, 0.995, 1.0), saturate(x_mask + rim * 0.72));
    }

    let out_a = saturate(a * in.alpha);
    if (out_a <= 0.001) {
        discard;
    }
    return output_color(rgb, out_a);
}
