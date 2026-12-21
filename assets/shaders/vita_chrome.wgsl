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
    rect_px: vec4<f32>,  // x, y (top-left), w, h in logical points
    params: vec4<f32>,   // x: corner_r, y: hover (0..1), z: active/editing (0..1), w: extra
    alpha: f32,
    kind: u32,
    _pad0: u32,
    _pad1: u32,
};

@group(0) @binding(1)
var<storage, read> instances: array<ChromeInstance>;

struct ChromeOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) rect_size: vec2<f32>,
    @location(2) @interpolate(flat) params: vec4<f32>,
    @location(3) @interpolate(flat) alpha: f32,
    @location(4) @interpolate(flat) kind: u32,
};

fn sd_rounded_box(p: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let r = min(radius, min(half_size.x, half_size.y));
    let q = abs(p) - (half_size - vec2<f32>(r));
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(0.00001, dot(ba, ba)), 0.0, 1.0);
    return length(pa - ba * h);
}

fn sd_triangle_left(p: vec2<f32>, tip: vec2<f32>, half_h: f32, base_w: f32) -> f32 {
    // Left-pointing isosceles arrowhead with apex at `tip` and base at `tip.x + base_w`
    let q = vec2<f32>(p.x - tip.x, abs(p.y - tip.y));
    let d_back = q.x - base_w;
    let slope_n = normalize(vec2<f32>(-half_h, base_w));
    let d_side = dot(q, slope_n);
    let d_left = -q.x;
    return max(max(d_back, d_side), d_left);
}

fn sd_magnifier(p: vec2<f32>) -> f32 {
    let lens = abs(length(p - vec2<f32>(-0.14, -0.14)) - 0.42) - 0.105;
    let handle = sd_segment(p, vec2<f32>(0.18, 0.18), vec2<f32>(0.64, 0.64)) - 0.115;
    return min(lens, handle);
}

@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> ChromeOut {
    let inst = instances[iid];
    let uv = quad_uv(vid);
    let px = inst.rect_px.xy + uv * inst.rect_px.zw;
    var out: ChromeOut;
    out.position = vec4<f32>(screen_ndc(px), 0.01, 1.0);
    out.uv = uv;
    out.rect_size = inst.rect_px.zw;
    out.params = inst.params;
    out.alpha = inst.alpha;
    out.kind = inst.kind;
    return out;
}

@fragment
fn fs_main(in: ChromeOut) -> @location(0) vec4<f32> {
    if (in.alpha <= 0.001) {
        discard;
    }

    let size = max(in.rect_size, vec2<f32>(1.0));
    let local_px = (in.uv - vec2<f32>(0.5)) * size;
    let half_sz = size * 0.5;

    var rgb = vec3<f32>(1.0);
    var a = 0.0;

    if (in.kind == 0u) {
        // ---- Kind 0: Opened Folder Recessed Beveled Glossy Dark Title Pill ("Favorites", Screenshot 2) ----
        let r_corner = in.params.x;
        let hover = in.params.y;
        let editing = in.params.z;
        let d = sd_rounded_box(local_px, half_sz - vec2<f32>(1.5), r_corner);
        let fill_mask = 1.0 - smoothstep(-0.75, 0.75, d);
        let border_band = exp(-pow(abs(d) / 1.1, 2.0));
        let outer_glow = exp(-pow(max(0.0, d) / 4.2, 2.0)) * (0.30 * editing + 0.12 * hover);

        // Theme-deep tinted translucent well with Sony's recessed dark top shadow + bright glossy bottom lip
        let deep_col = scene.theme_deep.rgb * 0.62;
        let tint_col = mix(scene.theme_tint.rgb, vec3<f32>(0.85, 0.94, 1.0), 0.35);
        let top_recess = smoothstep(0.24, 0.0, in.uv.y) * 0.42;
        let mid_gloss = smoothstep(0.55, 0.16, in.uv.y) * 0.10;
        let bot_lip = smoothstep(0.76, 0.99, in.uv.y) * 0.22;
        let inner_col = clamp(
            deep_col * (1.0 - top_recess) + tint_col * (mid_gloss + bot_lip + hover * 0.10 + editing * 0.12),
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );

        // Top rim is recessed dark-tinted, bottom rim catches crisp pale crystal light (exact Screenshot 2!)
        let rim_lit_col = mix(
            mix(scene.theme_tint.rgb, vec3<f32>(0.86, 0.95, 1.0), 0.72),
            vec3<f32>(0.96, 0.99, 1.0),
            clamp(hover * 0.45 + editing * 0.92, 0.0, 1.0),
        );
        let rim_dark_col = scene.theme_deep.rgb * 0.25;
        let border_col = mix(rim_dark_col, rim_lit_col, clamp(in.uv.y * 1.15 + editing * 0.75 + hover * 0.35, 0.15, 1.0));

        let fill_a = (0.56 + 0.12 * editing) * fill_mask;
        let border_a = (0.58 + 0.22 * hover + 0.36 * editing) * border_band;
        a = clamp(fill_a + border_a * (1.0 - fill_a * 0.30) + outer_glow, 0.0, 0.96);
        rgb = mix(inner_col, border_col, clamp(border_a * 0.92 + outer_glow, 0.0, 1.0));
    } else if (in.kind == 1u) {
        // ---- Kind 1: Inline Text Caret ----
        let d = sd_rounded_box(local_px, half_sz, min(half_sz.x, half_sz.y));
        a = 1.0 - smoothstep(-0.6, 0.6, d);
        rgb = vec3<f32>(0.96, 0.99, 1.0);
    } else if (in.kind == 2u) {
        // ---- Kind 2: Edit Mode Home Page Translucent Rounded Glass Frame Border (Screenshot 3) ----
        let r_corner = in.params.x;
        let d = sd_rounded_box(local_px, half_sz - vec2<f32>(1.5), r_corner);
        let inside = 1.0 - smoothstep(-0.7, 0.7, d);
        let stroke = 1.0 - smoothstep(0.75, 1.65, abs(d));
        let soft_halo = exp(-pow(abs(d) / 2.6, 2.0)) * 0.16;
        let inner_frost = inside * 0.045;
        let top_bevel = smoothstep(0.18, 0.0, in.uv.y) * stroke * 0.22;

        rgb = mix(scene.theme_tint.rgb, vec3<f32>(0.92, 0.98, 1.0), 0.78 + top_bevel);
        a = clamp(stroke * 0.56 + soft_halo + inner_frost, 0.0, 0.76);
    } else if (in.kind == 3u) {
        // ---- Kind 3: PS Vita White Glossy Circular '...' Options Badge (Screenshots 2 & 3) ----
        // Quad is padded so badge radius occupies 0.72 of half-size, leaving room for crisp shadow
        let p = in.uv * 2.0 - vec2<f32>(1.0);
        let badge_r = 0.72;
        let d = length(p) / badge_r;

        // Soft drop shadow behind the white circle
        let d_sh = length(p - vec2<f32>(0.04, 0.08)) / badge_r;
        let shadow_a = exp(-pow(max(0.0, d_sh - 0.55) / 0.38, 2.0)) * 0.42 * smoothstep(1.38, 0.90, d_sh);

        let body_mask = 1.0 - smoothstep(0.95, 1.03, d);
        let hover = in.params.y;

        // Glossy 3D pearl-white button shading
        let dome_grad = mix(vec3<f32>(0.98, 0.99, 1.0), vec3<f32>(0.80, 0.83, 0.87), clamp(p.y * 0.65 + 0.52, 0.0, 1.0));
        let top_spec = exp(-dot((p - vec2<f32>(-0.08, -0.34)) / vec2<f32>(0.42, 0.24), (p - vec2<f32>(-0.08, -0.34)) / vec2<f32>(0.42, 0.24)) * 2.0) * 0.30;
        let rim_dark = smoothstep(0.84, 1.00, d) * 0.14;
        var btn_col = clamp(dome_grad + vec3<f32>(1.0) * top_spec - vec3<f32>(rim_dark), vec3<f32>(0.0), vec3<f32>(1.0));
        btn_col = mix(btn_col, vec3<f32>(0.88, 0.96, 1.0), hover * 0.45);

        // Three crisp dark-charcoal horizontal dots ('• • •')
        let dot_r = 0.095;
        let d0 = length(p - vec2<f32>(-0.32, 0.0)) - dot_r;
        let d1 = length(p - vec2<f32>( 0.00, 0.0)) - dot_r;
        let d2 = length(p - vec2<f32>( 0.32, 0.0)) - dot_r;
        let dots_d = min(min(d0, d1), d2);
        let dots_mask = (1.0 - smoothstep(-0.025, 0.025, dots_d)) * body_mask;
        let dot_col = mix(vec3<f32>(0.36, 0.39, 0.44), vec3<f32>(0.10, 0.42, 0.85), hover);
        btn_col = mix(btn_col, dot_col, dots_mask);

        a = clamp(body_mask + shadow_a * (1.0 - body_mask), 0.0, 0.98);
        let premul = btn_col * body_mask + vec3<f32>(0.02, 0.04, 0.10) * shadow_a * (1.0 - body_mask);
        rgb = premul / max(0.001, a);
    } else if (in.kind == 4u) {
        // ---- Kind 4: Bottom-Left Glossy Dark Charcoal Circular Back Button with White U-Turn Arrow ----
        let p = in.uv * 2.0 - vec2<f32>(1.0);
        let d = length(p);
        let hover = in.params.y;

        let outer_shadow = exp(-pow(max(0.0, d - 0.92) / 0.10, 2.0)) * 0.42 * smoothstep(1.06, 0.94, d);
        let circle_mask = 1.0 - smoothstep(0.92, 0.955, d);

        // Glossy charcoal/slate dome shading (Screenshots 2 & 3!)
        let base_dark = mix(vec3<f32>(0.24, 0.27, 0.32), vec3<f32>(0.11, 0.13, 0.16), clamp(p.y * 0.55 + 0.55, 0.0, 1.0));
        let gloss_crescent = smoothstep(0.18, -0.78, p.y)
            * smoothstep(0.92, 0.30, d)
            * (0.28 + 0.14 * hover);
        let rim_bevel = smoothstep(0.84, 0.93, d) * smoothstep(0.96, 0.92, d) * (0.45 + 0.22 * hover);
        var btn_col = clamp(
            base_dark + vec3<f32>(0.78, 0.84, 0.92) * gloss_crescent + vec3<f32>(0.76, 0.82, 0.90) * rim_bevel + vec3<f32>(0.08) * hover,
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );

        // Crisp white PS Vita curved U-turn back arrow ('↩') placed cleanly in the visible top-right quadrant
        let ap = (p - vec2<f32>(0.24, -0.22)) / 0.40;
        let stroke_w = 0.145;
        // Top horizontal shaft (x: -0.18 .. 0.24, y: -0.26)
        let d_top = sd_segment(ap, vec2<f32>(-0.22, -0.26), vec2<f32>(0.20, -0.26)) - stroke_w;
        // Right semicircular U-bend centered at (0.20, 0.02) with radius 0.28, right half (x >= 0.20)
        let u_rel = ap - vec2<f32>(0.20, 0.02);
        let u_arc = select(
            min(length(u_rel - vec2<f32>(0.0, -0.28)), length(u_rel - vec2<f32>(0.0, 0.28))),
            abs(length(u_rel) - 0.28),
            u_rel.x >= 0.0,
        ) - stroke_w;
        // Bottom horizontal return tail (x: -0.06 .. 0.20, y: +0.30)
        let d_bot = sd_segment(ap, vec2<f32>(-0.08, 0.30), vec2<f32>(0.20, 0.30)) - stroke_w;
        // Crisp left-pointing triangular arrowhead on the top shaft
        let d_head = sd_triangle_left(ap, vec2<f32>(-0.66, -0.26), 0.34, 0.46);
        let arrow_d = min(min(d_top, u_arc), min(d_bot, d_head));
        let arrow_mask = (1.0 - smoothstep(-0.04, 0.04, arrow_d)) * circle_mask;

        // Subtle drop shadow under the white arrow for crisp Vita depth
        let arrow_sh_d = sd_segment(ap - vec2<f32>(0.0, 0.05), vec2<f32>(-0.42, -0.26), vec2<f32>(0.20, -0.26)) - stroke_w;
        let arrow_sh = (1.0 - smoothstep(-0.08, 0.10, arrow_sh_d)) * 0.24 * (1.0 - arrow_mask);

        btn_col = btn_col * (1.0 - arrow_sh);
        btn_col = mix(btn_col, vec3<f32>(0.97, 0.98, 1.0), arrow_mask);

        let body_a = 0.88 * circle_mask;
        a = clamp(body_a + outer_shadow * (1.0 - body_a), 0.0, 0.96);
        let premul = btn_col * body_a + vec3<f32>(0.01, 0.02, 0.06) * outer_shadow * (1.0 - body_a);
        rgb = premul / max(0.001, a);
    } else if (in.kind == 5u) {
        // ---- Kind 5: Edit Mode Wallpaper / Theme Mini-Icon Button (Screenshot 3 bottom-right in frame) ----
        let hover = in.params.y;
        let d = sd_rounded_box(local_px, half_sz - vec2<f32>(2.0), 6.0);
        let inside = 1.0 - smoothstep(-0.7, 0.7, d);
        let border = 1.0 - smoothstep(1.0, 2.2, abs(d));

        // Miniature wavy landscape curve inside the frame
        let wave_y = 0.62 + 0.14 * sin((in.uv.x - 0.15) * 4.4);
        let wave_fill = smoothstep(wave_y - 0.04, wave_y + 0.04, in.uv.y) * inside;

        let bg_a = (0.16 + 0.16 * hover) * inside;
        let fg_a = clamp(border * 0.92 + wave_fill * 0.72, 0.0, 1.0);
        a = clamp(max(bg_a, fg_a), 0.0, 0.96);
        rgb = mix(scene.theme_tint.rgb * 0.7 + vec3<f32>(0.3), vec3<f32>(0.95, 0.98, 1.0), clamp(border + wave_fill * 0.85 + hover * 0.25, 0.0, 1.0));
    } else if (in.kind == 6u) {
        // ---- Kind 6: Edit Mode White Glossy '+' Tab Button with Left Pointer Beak (Screenshot 3) ----
        // Quad is wider on the left to hold the signature PS Vita leftward pointer beak toward the page border!
        let aspect = size.x / max(size.y, 1.0);
        // Shift circle center slightly right inside the wider quad so the circle sits right on `new_folder_btn_center`
        let p = vec2<f32>((in.uv.x * 2.0 - 1.0) * aspect - (aspect - 1.0) * 0.42, in.uv.y * 2.0 - 1.0);
        let hover = in.params.y;
        let r_btn = 0.74;

        // Fuse circle with smooth leftward speech-bubble pointer beak pointing to the page edge
        let d_circ = length(p) - r_btn;
        let d_beak = sd_triangle_left(p, vec2<f32>(-r_btn * 1.62, 0.0), r_btn * 0.46, r_btn * 1.05);
        let d_shape = min(d_circ, d_beak);

        let p_sh = p - vec2<f32>(0.04, 0.08);
        let d_sh_circ = length(p_sh) - r_btn;
        let d_sh_beak = sd_triangle_left(p_sh, vec2<f32>(-r_btn * 1.62, 0.0), r_btn * 0.46, r_btn * 1.05);
        let d_sh = min(d_sh_circ, d_sh_beak);
        let shadow_a = exp(-pow(max(0.0, d_sh) / 0.24, 2.0)) * 0.36 * (1.0 - smoothstep(0.18, 0.42, d_sh));
        let body_mask = 1.0 - smoothstep(-0.028, 0.028, d_shape);

        let pearl = mix(vec3<f32>(0.98, 0.99, 1.0), vec3<f32>(0.84, 0.90, 0.96), clamp(p.y * 0.65 + 0.5, 0.0, 1.0));
        var btn_col = mix(pearl, vec3<f32>(0.88, 0.97, 1.0), hover * 0.45);

        // Crisp Vita sky-teal '+' cross centered inside the circular head
        let d_h = sd_rounded_box(p, vec2<f32>(0.30, 0.088), 0.03);
        let d_v = sd_rounded_box(p, vec2<f32>(0.088, 0.30), 0.03);
        let plus_mask = (1.0 - smoothstep(-0.025, 0.025, min(d_h, d_v))) * body_mask;
        let plus_col = mix(vec3<f32>(0.22, 0.60, 0.85), vec3<f32>(0.06, 0.44, 0.88), hover);
        btn_col = mix(btn_col, plus_col, plus_mask);

        a = clamp(body_mask + shadow_a * (1.0 - body_mask), 0.0, 0.98);
        let premul = btn_col * body_mask + vec3<f32>(0.02, 0.05, 0.12) * shadow_a * (1.0 - body_mask);
        rgb = premul / max(0.001, a);
    } else if (in.kind == 7u) {
        // ---- Kind 7: Drag-to-Stack Translucent Crystal Folder Preview Halo ----
        let p = in.uv * 2.0 - vec2<f32>(1.0);
        let r = length(p);
        if (r > 1.0) {
            discard;
        }
        let glass_col = mix(scene.theme_tint.rgb, vec3<f32>(0.84, 0.95, 1.0), 0.62);
        let inner_fill = 0.24 + pow(r, 2.4) * 0.38;
        let bright_rim = exp(-pow((r - 0.94) / 0.045, 2.0)) * 0.85;
        let top_sheen = smoothstep(0.10, -0.78, p.y) * smoothstep(0.95, 0.45, r) * 0.32;
        rgb = clamp(glass_col + vec3<f32>(1.0) * (bright_rim * 0.55 + top_sheen), vec3<f32>(0.0), vec3<f32>(1.0));
        a = clamp(inner_fill + bright_rim * 0.65, 0.0, 0.92);
    } else if (in.kind == 8u) {
        // ---- Kind 8: PS Vita Frosted Translucent '...' Popup Menu Card ----
        let pad = 12.0;
        let d = sd_rounded_box(local_px, half_sz - vec2<f32>(pad), in.params.x);
        let body = 1.0 - smoothstep(-0.7, 0.7, d);
        let border = 1.0 - smoothstep(0.5, 1.5, abs(d));
        let shadow = exp(-pow(max(0.0, d - 0.5) / 7.5, 2.0)) * 0.42 * (1.0 - body);

        let card_grad = mix(vec3<f32>(0.97, 0.985, 1.0), vec3<f32>(0.90, 0.94, 0.98), in.uv.y);
        let card_col = mix(card_grad, vec3<f32>(1.0), border * 0.65);
        let body_a = body * 0.95;
        a = clamp(body_a + shadow, 0.0, 0.98);
        let premul = card_col * body_a + vec3<f32>(0.01, 0.03, 0.09) * shadow;
        rgb = premul / max(0.001, a);
    } else if (in.kind == 9u) {
        // ---- Kind 9: Popup Menu Row Hover Selection Pill ----
        let d = sd_rounded_box(local_px, half_sz, in.params.x);
        let mask = 1.0 - smoothstep(-0.7, 0.7, d);
        let top_gloss = smoothstep(0.65, 0.0, in.uv.y) * 0.16;
        rgb = clamp(vec3<f32>(0.14, 0.52, 0.94) + vec3<f32>(top_gloss), vec3<f32>(0.0), vec3<f32>(1.0));
        a = mask * 0.90;
    } else if (in.kind == 10u) {
        // ---- Kind 10: Quick Search Magnifying Glass Icon ----
        let p = in.uv * 2.0 - vec2<f32>(1.0);
        let icon_mask = 1.0 - smoothstep(-0.055, 0.055, sd_magnifier(p));
        let sh = (1.0 - smoothstep(-0.08, 0.14, sd_magnifier(p - vec2<f32>(0.04, 0.08)))) * 0.34 * (1.0 - icon_mask);
        let fg = mix(scene.theme_tint.rgb, vec3<f32>(0.96, 0.99, 1.0), 0.86);
        a = clamp(icon_mask * 0.92 + sh, 0.0, 0.96);
        let premul = fg * (icon_mask * 0.92) + vec3<f32>(0.01, 0.03, 0.09) * sh;
        rgb = premul / max(0.001, a);
    } else if (in.kind == 11u) {
        // ---- Kind 11: Quick Search Translucent Crystal '×' Clear Button ----
        let p = in.uv * 2.0 - vec2<f32>(1.0);
        let hover = in.params.y;
        let d_circ = length(p) - 0.84;
        let body = 1.0 - smoothstep(-0.05, 0.05, d_circ);
        let rim = exp(-pow(abs(d_circ) / 0.09, 2.0)) * (0.48 + 0.34 * hover);

        let d_x = min(
            sd_segment(p, vec2<f32>(-0.30, -0.30), vec2<f32>(0.30, 0.30)),
            sd_segment(p, vec2<f32>(-0.30, 0.30), vec2<f32>(0.30, -0.30)),
        ) - 0.095;
        let x_mask = (1.0 - smoothstep(-0.045, 0.045, d_x)) * body;

        let well = mix(scene.theme_tint.rgb, vec3<f32>(0.88, 0.95, 1.0), 0.52 + 0.28 * hover);
        let fill_a = body * (0.24 + 0.24 * hover);
        let fg_a = clamp(fill_a + rim * (1.0 - fill_a * 0.35), 0.0, 0.94);
        a = clamp(max(fg_a, x_mask * 0.96), 0.0, 0.96);
        rgb = mix(well, vec3<f32>(0.98, 0.995, 1.0), clamp(x_mask + rim * 0.72, 0.0, 1.0));
    }

    let out_a = clamp(a * in.alpha, 0.0, 1.0);
    if (out_a <= 0.001) {
        discard;
    }
    let out_rgb = select(rgb, srgb_to_linear(rgb), scene.target_is_srgb > 0.5);
    return vec4<f32>(out_rgb * out_a, out_a);
}
