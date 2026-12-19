use std::sync::Arc;

use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::config::i18n::L10n;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ToggleLauncher,
    OpenSettingsStandalone,
    RescanApps,
    SortAppsAz,
    ResetLayoutOrder,
    Quit,
}

const ID_TOGGLE: &str = "apparea.toggle";
const ID_SETTINGS: &str = "apparea.settings";
const ID_RESCAN: &str = "apparea.rescan";
const ID_SORT_AZ: &str = "apparea.sort_az";
const ID_RESET_ORDER: &str = "apparea.reset_order";
const ID_QUIT: &str = "apparea.quit";

const TRAY_ICON_SIZE: usize = 36;

/// Cross-platform system tray / macOS menu-bar controller wired into `EventLoopProxy<UserEvent>`.
/// Defaults to a native monochrome macOS template glyph matching neighboring menu-bar icons,
/// with live toggles for colorful orb mode and showing/hiding the menu bar icon.
pub struct TrayController {
    tray: TrayIcon,
    visible: bool,
    colorful: bool,
    item_toggle: MenuItem,
    item_settings: MenuItem,
    item_rescan: MenuItem,
    item_sort_az: MenuItem,
    item_reset_order: MenuItem,
    item_quit: MenuItem,
}

impl TrayController {
    pub fn start<F>(l10n: L10n, visible: bool, colorful: bool, on_action: F) -> Option<Self>
    where
        F: Fn(TrayAction) + Send + Sync + Clone + 'static,
    {
        let menu = Menu::new();
        let item_toggle = MenuItem::with_id(ID_TOGGLE, l10n.menu_show_apparea(), true, None);
        let item_settings = MenuItem::with_id(ID_SETTINGS, l10n.menu_settings(), true, None);
        let item_rescan = MenuItem::with_id(ID_RESCAN, l10n.menu_rescan_apps(), true, None);
        let item_sort_az = MenuItem::with_id(ID_SORT_AZ, l10n.menu_sort_az(), true, None);
        let item_reset_order =
            MenuItem::with_id(ID_RESET_ORDER, l10n.menu_reset_layout_order(), true, None);
        let item_quit = MenuItem::with_id(ID_QUIT, l10n.menu_quit(), true, None);

        let _ = menu.append(&item_toggle);
        let _ = menu.append(&item_settings);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&item_rescan);
        let _ = menu.append(&item_sort_az);
        let _ = menu.append(&item_reset_order);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&item_quit);

        let icon = build_tray_icon(colorful)?;
        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("AppArea");
        #[cfg(target_os = "macos")]
        let builder = if colorful {
            builder.with_icon(icon)
        } else {
            builder.with_icon_templated(icon)
        };
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon);
        let tray = builder.build().ok()?;

        if !visible {
            let _ = tray.set_visible(false);
        }

        let on_menu = on_action.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |ev: MenuEvent| {
            let action = match ev.id {
                MenuId(ref id) if id == ID_TOGGLE => Some(TrayAction::ToggleLauncher),
                MenuId(ref id) if id == ID_SETTINGS => Some(TrayAction::OpenSettingsStandalone),
                MenuId(ref id) if id == ID_RESCAN => Some(TrayAction::RescanApps),
                MenuId(ref id) if id == ID_SORT_AZ => Some(TrayAction::SortAppsAz),
                MenuId(ref id) if id == ID_RESET_ORDER => Some(TrayAction::ResetLayoutOrder),
                MenuId(ref id) if id == ID_QUIT => Some(TrayAction::Quit),
                _ => None,
            };
            if let Some(a) = action {
                on_menu(a);
            }
        })));

        TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                on_action(TrayAction::ToggleLauncher);
            }
        }));

        Some(Self {
            tray,
            visible,
            colorful,
            item_toggle,
            item_settings,
            item_rescan,
            item_sort_az,
            item_reset_order,
            item_quit,
        })
    }

    pub fn refresh_labels(&self, l10n: L10n, launcher_visible: bool) {
        self.item_toggle.set_text(if launcher_visible {
            l10n.menu_hide_apparea()
        } else {
            l10n.menu_show_apparea()
        });
        self.item_settings.set_text(l10n.menu_settings());
        self.item_rescan.set_text(l10n.menu_rescan_apps());
        self.item_sort_az.set_text(l10n.menu_sort_az());
        self.item_reset_order
            .set_text(l10n.menu_reset_layout_order());
        self.item_quit.set_text(l10n.menu_quit());
    }

    /// Live-updates menu bar icon visibility and monochrome-template vs. colorful Vita orb style.
    pub fn apply_appearance(&mut self, visible: bool, colorful: bool) {
        if colorful != self.colorful {
            if let Some(icon) = build_tray_icon(colorful) {
                #[cfg(target_os = "macos")]
                if colorful {
                    let _ = self.tray.set_icon(Some(icon));
                } else {
                    let _ = self.tray.set_icon_templated(Some(icon));
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = self.tray.set_icon(Some(icon));
                }
            }
            self.colorful = colorful;
        }
        if visible != self.visible {
            let _ = self.tray.set_visible(visible);
            self.visible = visible;
        }
    }
}

fn build_tray_icon(colorful: bool) -> Option<Icon> {
    let rgba = if colorful {
        build_tray_color_rgba(TRAY_ICON_SIZE)
    } else {
        build_tray_template_rgba(TRAY_ICON_SIZE)
    };
    Icon::from_rgba(rgba, TRAY_ICON_SIZE as u32, TRAY_ICON_SIZE as u32).ok()
}

/// 4x4 supersampled monochrome template Vita glass orb (`36×36` @2x Retina for `18×18pt` menu bar).
/// Uses pure black RGB with anti-aliased alpha so macOS template rendering adapts automatically
/// to Light and Dark menu bars identically to system status icons.
fn build_tray_template_rgba(size: usize) -> Vec<u8> {
    let mut rgba = vec![0_u8; size * size * 4];
    let center = (size as f32) * 0.5;
    // Matches the optical weight of native 18pt macOS menu bar circle glyphs (~15pt diameter)
    let radius = (size as f32) * 0.415;

    // Upper-left-to-top curved glass highlight arc (punched out in negative space)
    let arc_r = 0.60_f32;
    let arc_half_thick = 0.105_f32;
    let a0 = -2.45_f32; // ~ -140° (upper-left)
    let a1 = -1.48_f32; // ~ -85°  (top)
    // Distinct secondary crisp specular glint dot at ~ -48°
    let dot_angle = -0.80_f32;
    let dot_cx = arc_r * dot_angle.cos();
    let dot_cy = arc_r * dot_angle.sin();
    let dot_r = 0.10_f32;

    for y in 0..size {
        for x in 0..size {
            let mut accum_a = 0.0_f32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) * 0.25;
                    let py = y as f32 + (sy as f32 + 0.5) * 0.25;
                    let nx = (px - center) / radius;
                    let ny = (py - center) / radius;
                    let r = nx.hypot(ny);

                    if r <= 1.0 {
                        // Signed distance to curved capsule arc along r = arc_r for angle in [a0, a1]
                        let ang = ny.atan2(nx);
                        let clamped_ang = ang.clamp(a0, a1);
                        let ax = arc_r * clamped_ang.cos();
                        let ay = arc_r * clamped_ang.sin();
                        let d_arc = (nx - ax).hypot(ny - ay) - arc_half_thick;
                        let d_dot = (nx - dot_cx).hypot(ny - dot_cy) - dot_r;
                        if d_arc > 0.0 && d_dot > 0.0 {
                            accum_a += 1.0;
                        }
                    }
                }
            }

            let alpha = (accum_a / 16.0).clamp(0.0, 1.0);
            let off = (y * size + x) * 4;
            rgba[off] = 0;
            rgba[off + 1] = 0;
            rgba[off + 2] = 0;
            rgba[off + 3] = (alpha * 255.0).round() as u8;
        }
    }

    rgba
}

/// 4x4 supersampled full-color Vita Blue glass orb (`36×36` @2x Retina) for optional colorful mode.
fn build_tray_color_rgba(size: usize) -> Vec<u8> {
    let mut rgba = vec![0_u8; size * size * 4];
    let center = (size as f32) * 0.5;
    let radius = (size as f32) * 0.425;

    for y in 0..size {
        for x in 0..size {
            let mut sum_r = 0.0_f32;
            let mut sum_g = 0.0_f32;
            let mut sum_b = 0.0_f32;
            let mut sum_a = 0.0_f32;

            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) * 0.25;
                    let py = y as f32 + (sy as f32 + 0.5) * 0.25;
                    let nx = (px - center) / radius;
                    let ny = (py - center) / radius;
                    let r = nx.hypot(ny);
                    if r > 1.0 {
                        continue;
                    }

                    let t = (ny * 0.5 + 0.5).clamp(0.0, 1.0);
                    let mut cr = 0.14 + (0.04 - 0.14) * t;
                    let mut cg = 0.62 + (0.28 - 0.62) * t;
                    let mut cb = 0.98 + (0.76 - 0.98) * t;

                    // Top specular crescent
                    let hsx = (nx + 0.08) / 0.55;
                    let hsy = (ny + 0.45) / 0.30;
                    let spec = (-(hsx * hsx + hsy * hsy) * 1.6).exp() * 0.72;
                    // Rim shimmer
                    let rim = ((r - 0.78) / 0.22).clamp(0.0, 1.0) * 0.45;
                    cr = (cr + spec + rim).clamp(0.0, 1.0);
                    cg = (cg + spec + rim).clamp(0.0, 1.0);
                    cb = (cb + spec + rim).clamp(0.0, 1.0);

                    sum_r += cr;
                    sum_g += cg;
                    sum_b += cb;
                    sum_a += 1.0;
                }
            }

            let off = (y * size + x) * 4;
            if sum_a > 0.0 {
                rgba[off] = ((sum_r / sum_a) * 255.0).round() as u8;
                rgba[off + 1] = ((sum_g / sum_a) * 255.0).round() as u8;
                rgba[off + 2] = ((sum_b / sum_a) * 255.0).round() as u8;
                rgba[off + 3] = ((sum_a / 16.0) * 255.0).round() as u8;
            }
        }
    }

    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_template_and_color_icons_render_crisply() {
        let tmpl = build_tray_template_rgba(TRAY_ICON_SIZE);
        let color = build_tray_color_rgba(TRAY_ICON_SIZE);
        assert_eq!(tmpl.len(), TRAY_ICON_SIZE * TRAY_ICON_SIZE * 4);
        assert_eq!(color.len(), TRAY_ICON_SIZE * TRAY_ICON_SIZE * 4);

        // Template icon must be pure black RGB with both solid orb pixels and carved specular cutouts
        let mut solid_tmpl = 0usize;
        for px in tmpl.chunks_exact(4) {
            assert_eq!([px[0], px[1], px[2]], [0, 0, 0]);
            if px[3] > 200 {
                solid_tmpl += 1;
            }
        }
        assert!(solid_tmpl > 400 && solid_tmpl < 800);

        // Colorful icon must have strong Vita Blue pixels
        let blue_px = color
            .chunks_exact(4)
            .filter(|px| px[3] > 200 && px[2] > px[0].saturating_add(40))
            .count();
        assert!(blue_px > 400);

        // Export a 4x preview strip comparing template (light/dark macOS bar) vs colorful orb
        let out_dir = std::path::Path::new("out/verify");
        if std::fs::create_dir_all(out_dir).is_ok() {
            type PanelSpec<'a> = (&'a [u8], [u8; 3], Option<[u8; 3]>);
            let scale = 4usize;
            let cell = TRAY_ICON_SIZE * scale;
            let w = cell * 4;
            let h = cell;
            let mut img = vec![0_u8; w * h * 4];
            let panels: [PanelSpec<'_>; 4] = [
                (&tmpl, [230, 229, 224], Some([29, 29, 31])), // Light macOS menu bar
                (&tmpl, [30, 30, 34], Some([242, 242, 246])),  // Dark macOS menu bar
                (&color, [230, 229, 224], None),               // Color orb on Light bar
                (&color, [30, 30, 34], None),                  // Color orb on Dark bar
            ];
            for (p_idx, (src, bg, tint)) in panels.iter().enumerate() {
                for y in 0..cell {
                    for x in 0..cell {
                        let sx = x / scale;
                        let sy = y / scale;
                        let sp = (sy * TRAY_ICON_SIZE + sx) * 4;
                        let a = f32::from(src[sp + 3]) / 255.0;
                        let fg = tint.unwrap_or([src[sp], src[sp + 1], src[sp + 2]]);
                        let dp = (y * w + (p_idx * cell + x)) * 4;
                        for c in 0..3 {
                            img[dp + c] =
                                (f32::from(fg[c]) * a + f32::from(bg[c]) * (1.0 - a)).round() as u8;
                        }
                        img[dp + 3] = 255;
                    }
                }
            }
            let _ = image::save_buffer(
                out_dir.join("tray_icon_preview.png"),
                &img,
                w as u32,
                h as u32,
                image::ColorType::Rgba8,
            );
        }
    }
}
