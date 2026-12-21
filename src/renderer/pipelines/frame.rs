use super::{
    BubbleInstance, ChromeInstance, CoinTransform, DotInstance, FolderBubbleInstance,
    FolderSphereInstance, LauncherRenderer, RippleInstance, SceneUniforms, ShadowInstance,
    WaveUniforms,
};
use crate::config::MAX_FOLDER_ITEMS;
use crate::config::i18n::L10n;
use crate::config::settings::VitaSettings;
use crate::config::themes::WavePalette;
use crate::engine::animation::compute_echo_shells;
use crate::engine::folder::{
    ContextMenuAction, ContextMenuState, FolderBubbleRenderState, FrameRenderSnapshot,
    OpenFolderRenderState,
};
use crate::engine::layout::{
    EditChromeMetrics, FolderViewMetrics, Point2, Rect2, Size2, VitaGridMetrics,
};
use crate::engine::physics::{BubbleRenderState, VitaPhysicsEngine};
use crate::engine::search::SearchRenderState;
use crate::renderer::text::LabelDrawRequest;

// Discriminants match the cases in vita_chrome.wgsl.
#[repr(u32)]
enum ChromeKind {
    Title = 0,
    Caret = 1,
    PageFrame = 2,
    Badge = 3,
    Back = 4,
    Theme = 5,
    NewFolder = 6,
    Merge = 7,
    Menu = 8,
    Selection = 9,
    SearchIcon = 10,
    ClearButton = 11,
}

fn square(center: Point2, radius: f64) -> Rect2 {
    Rect2::from_center(center, radius * 2.0, radius * 2.0)
}

fn rect_data(rect: Rect2) -> [f32; 4] {
    [
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
    ]
}

impl ChromeInstance {
    fn new(kind: ChromeKind, rect: Rect2, alpha: f32) -> Self {
        Self {
            rect_px: rect_data(rect),
            params: [0.0; 4],
            alpha,
            kind: kind as u32,
            _pad: [0; 2],
        }
    }

    fn rounded(mut self, radius: f32) -> Self {
        self.params[0] = radius;
        self
    }

    fn hovered(mut self, hovered: bool) -> Self {
        self.params[1] = f32::from(hovered);
        self
    }
}

struct BubbleGrid<'a> {
    settings: &'a VitaSettings,
    scale: f64,
    gyro_offset: [f64; 2],
    hovered: Option<&'a str>,
    edit_alpha: f32,
    label_width: f64,
    label_gap: f64,
    font_size: f64,
    in_folder: bool,
}

impl BubbleGrid<'_> {
    fn shadow(&self, st: &BubbleRenderState<'_>, strength: f32) -> Option<ShadowInstance> {
        let settings = self.settings;
        let boost = st.shadow_boost;
        let opacity = settings.shadow_opacity as f32 * st.alpha * boost.clamp(0.0, 1.35) * strength;
        if settings.shadow_opacity <= 0.005 || opacity <= 0.005 || st.zoom_blur_amount >= 0.35 {
            return None;
        }
        let scale = f64::from(st.scale);
        let y = settings.shadow_offset_y * scale * (0.65 + 0.35 * f64::from(boost));
        let radius = st.radius * scale * settings.shadow_scale * (0.88 + 0.14 * f64::from(boost));
        Some(ShadowInstance {
            center_px: [
                (st.screen_center.x + self.gyro_offset[0]) as f32,
                (st.screen_center.y + y + self.gyro_offset[1]) as f32,
            ],
            radius_px: radius as f32,
            opacity: opacity * (1.0 - st.zoom_blur_amount * 2.5).max(0.0),
            softness: settings.shadow_softness as f32 * (0.85 + 0.15 * boost),
            _pad: [0.0; 3],
        })
    }

    fn badge(&self, st: &BubbleRenderState<'_>) -> ChromeInstance {
        let (center, radius) = EditChromeMetrics::ellipsis_badge_for_bubble(
            st.screen_center,
            st.radius * f64::from(st.scale),
        );
        ChromeInstance::new(
            ChromeKind::Badge,
            square(center, radius / 0.72),
            self.edit_alpha * st.alpha,
        )
        .hovered(self.hovered == Some(st.app_id))
    }

    fn label<'a>(&self, st: &BubbleRenderState<'a>) -> LabelDrawRequest<'a> {
        let top =
            st.screen_center.y + st.radius * f64::from(st.scale * st.squash_y) + self.label_gap;
        LabelDrawRequest {
            app_id: if self.in_folder {
                format!("__folder_mem_{}", st.app_id).into()
            } else {
                st.app_id.into()
            },
            text: st.name.into(),
            center_x_px: (st.screen_center.x * self.scale) as f32,
            top_y_px: (top * self.scale) as f32,
            max_width_px: (self.label_width * self.scale) as f32,
            font_size_px: (self.font_size * self.scale) as f32,
            alpha: st.label_alpha,
            shadow_strength: self.settings.label_shadow_strength as f32,
            scale_factor: self.scale as f32,
            color: [255; 3],
            bold: false,
            left_aligned: false,
        }
    }
}

impl LauncherRenderer {
    pub(super) fn write_uniforms(
        &mut self,
        queue: &wgpu::Queue,
        vp_pts: Size2,
        physics: &VitaPhysicsEngine,
        settings: &VitaSettings,
        target: WavePalette,
        dt: f64,
    ) {
        let vp_f32 = [vp_pts.width as f32, vp_pts.height as f32];

        let palette = self.active_palette.map_or(target, |current| {
            let blend = (1.0 - (-dt.max(0.0) * 7.5).exp()).clamp(0.0, 1.0) as f32;
            current.lerp(&target, blend)
        });
        self.active_palette = Some(palette);
        let target_is_srgb = f32::from(self.color_format.is_srgb());
        let rgba = |[r, g, b]: [f32; 3]| [r, g, b, 1.0];

        let extra_page_hue = if settings.per_page_hue_shift {
            physics.scroll_offset * 28.0
        } else {
            0.0
        };
        let total_hue_rad = (settings.hue_shift + extra_page_hue).to_radians() as f32;

        let wave_u = WaveUniforms {
            viewport_size: vp_f32,
            time: physics.elapsed_time as f32,
            scroll_offset: physics.scroll_offset as f32,
            bg_alpha: physics.background_alpha,
            hue_shift_rad: total_hue_rad,
            saturation: settings.wave_saturation as f32,
            brightness: settings.wave_brightness as f32,
            wave_speed: settings.wave_speed as f32,
            wave_amplitude: settings.wave_amplitude as f32,
            wave_glow: settings.wave_glow_intensity as f32,
            scroll_parallax: settings.wave_scroll_parallax as f32,
            gyro_offset: physics.gyro_offset,
            motes_intensity: settings.floating_motes_intensity as f32,
            gyro_strength: settings.gyro_parallax_strength as f32,
            top_color: rgba(palette.top_color),
            mid_color: rgba(palette.mid_color),
            glow_color: rgba(palette.glow_color),
            bottom_color: rgba(palette.bottom_color),
            ribbon_tint: rgba(palette.ribbon_tint),
            target_is_srgb,
            _pad: [0.0; 3],
        };
        queue.write_buffer(&self.wave_uniform_buf, 0, bytemuck::bytes_of(&wave_u));

        let theme_tint = [
            palette.glow_color[0] * 0.55 + palette.mid_color[0] * 0.45,
            palette.glow_color[1] * 0.55 + palette.mid_color[1] * 0.45,
            palette.glow_color[2] * 0.55 + palette.mid_color[2] * 0.45,
            1.0,
        ];
        let scene_u = SceneUniforms {
            viewport_size: vp_f32,
            gyro_offset: physics.gyro_offset,
            gyro_strength: settings.gyro_parallax_strength as f32,
            coin_thickness: settings.coin_thickness as f32,
            lens_refraction: settings.lens_refraction as f32,
            specular_intensity: settings.specular_intensity as f32,
            specular_size: settings.specular_size as f32,
            rim_fresnel_glow: settings.rim_fresnel_glow as f32,
            bottom_bounce_glow: settings.bottom_bounce_glow as f32,
            back_frost_opacity: settings.back_frost_opacity as f32,
            icon_crop_zoom: settings.icon_crop_zoom as f32,
            icon_vibrancy: settings.icon_vibrancy as f32,
            target_is_srgb,
            _pad0: 0.0,
            theme_tint,
            theme_deep: wave_u.top_color,
        };
        queue.write_buffer(&self.scene_uniform_buf, 0, bytemuck::bytes_of(&scene_u));
    }

    pub(super) fn stage_frame<'a>(
        &mut self,
        physics: &'a VitaPhysicsEngine,
        settings: &VitaSettings,
        vp_pts: Size2,
        scale: f64,
    ) -> Vec<LabelDrawRequest<'a>> {
        // Reuse each layer’s staging storage.
        self.ripples.cpu.clear();
        self.chrome_back.cpu.clear();
        self.shadows.cpu.clear();
        self.bubbles.cpu.clear();
        self.folder_bubbles.cpu.clear();
        self.chrome_home_badges.cpu.clear();
        self.folder_sphere.cpu.clear();
        self.chrome_folder_back.cpu.clear();
        self.folder_shadows.cpu.clear();
        self.folder_members.cpu.clear();
        self.bursts.cpu.clear();
        self.dots.cpu.clear();
        self.chrome_front.cpu.clear();

        if physics.background_alpha > 0.01 {
            for ripple in physics.active_ripples() {
                let eased_p = 1.0 - (1.0 - ripple.progress).powf(2.4);
                let r = ripple.start_radius
                    + (ripple.end_radius - ripple.start_radius) * f64::from(eased_p);
                self.ripples.cpu.push(RippleInstance {
                    rect_px: rect_data(square(ripple.center, r)),
                    alpha: physics.background_alpha,
                    progress: ripple.progress,
                    intensity: ripple.intensity,
                    _pad0: 0.0,
                });
            }
        }

        let metrics = VitaGridMetrics::new(vp_pts, settings);
        let chrome_metrics = EditChromeMetrics::new(vp_pts, &metrics);
        let fm = FolderViewMetrics::new(vp_pts, settings);
        let snapshot = physics.frame_with_metrics(&metrics, &fm, settings);
        let mut labels = Vec::new();
        if settings.show_labels {
            labels.reserve(
                snapshot.home_app_bubbles.len()
                    + snapshot.home_folder_bubbles.len()
                    + snapshot
                        .open_folder
                        .as_ref()
                        .map_or(0, |folder| folder.members.len() + 1)
                    + snapshot
                        .search
                        .as_ref()
                        .map_or(0, |search| search.bubbles.len() * 2 + 2),
            );
        }

        let open_p = snapshot
            .open_folder
            .as_ref()
            .map_or(0.0_f32, |of| of.progress);
        let search_p = snapshot.search.as_ref().map_or(0.0_f32, |s| s.progress);
        let home_chrome_a = snapshot.edit_mode_alpha
            * (1.0 - open_p * 1.8).clamp(0.0, 1.0)
            * (1.0 - search_p * 1.8).clamp(0.0, 1.0);

        let total_pages = metrics.page_count(physics.items.len());
        if home_chrome_a > 0.01 {
            self.stage_edit_controls(
                &chrome_metrics,
                &snapshot,
                total_pages,
                physics.scroll_offset,
                home_chrome_a,
            );
        }
        if let Some((center, radius, alpha)) = snapshot.merge_preview {
            self.chrome_back.cpu.push(ChromeInstance::new(
                ChromeKind::Merge,
                square(center, radius),
                alpha * physics.background_alpha,
            ));
        }

        let grid = BubbleGrid {
            settings,
            scale,
            gyro_offset: [
                f64::from(physics.gyro_offset[0]) * 7.5 * settings.gyro_parallax_strength,
                f64::from(physics.gyro_offset[1]) * 5.0 * settings.gyro_parallax_strength,
            ],
            hovered: snapshot.hovered_ellipsis_id,
            edit_alpha: home_chrome_a,
            label_width: (metrics.col_pitch * 0.92).max(110.0),
            label_gap: metrics.label_gap,
            font_size: metrics.label_font_size,
            in_folder: false,
        };
        self.stage_bubbles(
            &grid,
            &snapshot.home_app_bubbles,
            &snapshot.home_folder_bubbles,
            &mut labels,
        );

        let dots_alpha = physics.ui_chrome_alpha
            * (1.0 - open_p * 2.2).clamp(0.0, 1.0)
            * (1.0 - search_p * 2.2).clamp(0.0, 1.0);
        if total_pages > 1 && dots_alpha > 0.01 {
            let quad_size = metrics.dot_radius * 6.2;
            for p in 0..total_pages {
                let center = metrics.dot_center(p, total_pages);
                let dist = (physics.scroll_offset as f32 - p as f32).abs();
                let active_weight = (1.0 - dist).max(0.0);
                self.dots.cpu.push(DotInstance {
                    rect_px: rect_data(square(center, quad_size * 0.5)),
                    alpha: dots_alpha,
                    active_weight,
                    _pad: [0.0; 2],
                });
            }
        }

        if let Some(of) = &snapshot.open_folder {
            self.stage_folder_title(of, scale, &mut labels);
            let grid = BubbleGrid {
                in_folder: true,
                edit_alpha: snapshot.edit_mode_alpha
                    * ((of.progress - 0.25) / 0.75).clamp(0.0, 1.0),
                label_width: (fm.col_pitch * 0.90).max(105.0),
                label_gap: fm.label_gap,
                font_size: fm.label_font_size,
                ..grid
            };
            self.stage_bubbles(&grid, &of.members, &[], &mut labels);
        }
        if let Some(search) = &snapshot.search {
            self.stage_search(
                search,
                &grid,
                L10n::new(settings.language),
                vp_pts,
                scale,
                &mut labels,
            );
        }

        if snapshot.back_button_alpha > 0.01 {
            let rect = square(
                chrome_metrics.back_btn_center,
                chrome_metrics.back_btn_radius / 0.92,
            );
            self.chrome_front.cpu.push(
                ChromeInstance::new(ChromeKind::Back, rect, snapshot.back_button_alpha)
                    .hovered(snapshot.back_btn_hovered),
            );
        }
        if let Some(menu) = snapshot.context_menu {
            self.stage_menu(
                menu,
                L10n::new(settings.language),
                vp_pts,
                scale,
                &mut labels,
            );
        }
        labels
    }

    fn stage_edit_controls(
        &mut self,
        chrome: &EditChromeMetrics,
        snapshot: &FrameRenderSnapshot<'_>,
        pages: usize,
        scroll: f64,
        alpha: f32,
    ) {
        // Include one dimmed trailing page for the bottom peek.
        for page in 0..=pages {
            let delta = page as f64 - scroll;
            if delta.abs() > 1.35 {
                continue;
            }
            let mut rect = chrome.page_frame;
            rect.y += delta * chrome.edit_page_pitch();
            let opacity = alpha
                * (1.0 - delta.abs() as f32 * 0.30).clamp(0.32, 1.0)
                * if page == pages { 0.68 } else { 1.0 };
            self.chrome_back.cpu.push(
                ChromeInstance::new(ChromeKind::PageFrame, rect, opacity)
                    .rounded(chrome.page_frame_radius as f32),
            );
        }
        self.chrome_back.cpu.push(
            ChromeInstance::new(ChromeKind::Theme, chrome.theme_btn_rect, alpha)
                .rounded(6.0)
                .hovered(snapshot.theme_btn_hovered),
        );

        // Account for the new-folder tab's pointer when centering the shader's circle.
        let radius = chrome.new_folder_btn_radius / 0.74;
        let center = chrome.new_folder_btn_center;
        let mut rect = Rect2::from_center(center, radius * 2.0 * 1.48, radius * 2.0);
        rect.x -= (1.48 - 1.0) * 0.42 * radius;
        self.chrome_back.cpu.push(
            ChromeInstance::new(ChromeKind::NewFolder, rect, alpha)
                .hovered(snapshot.new_folder_btn_hovered),
        );
    }

    fn stage_folder_title<'a>(
        &mut self,
        of: &OpenFolderRenderState<'a>,
        scale: f64,
        labels: &mut Vec<LabelDrawRequest<'a>>,
    ) {
        if of.progress <= 0.002 {
            return;
        }
        self.folder_sphere.cpu.push(FolderSphereInstance {
            center_px: [of.sphere_center.x as f32, of.sphere_center.y as f32],
            radius_px: of.sphere_radius as f32,
            progress: of.progress,
        });
        let pill_a = ((of.progress - 0.18) / 0.82).clamp(0.0, 1.0);
        if pill_a <= 0.01 {
            return;
        }
        let pill = of.title_pill;
        let mut title = ChromeInstance::new(ChromeKind::Title, pill, pill_a)
            .rounded((pill.height * 0.22).clamp(8.0, 14.0) as f32)
            .hovered(of.title_hovered);
        title.params[2] = f32::from(of.is_editing_title);
        self.chrome_folder_back.cpu.push(title);

        let title_font_px = (of.title_font_size * scale) as f32;
        let title_line_h_pts = of.title_font_size * 1.24;
        let title_top_pts = pill.y + (pill.height - title_line_h_pts) * 0.5;
        let title_center_x_pts = pill.x + pill.width * 0.5;

        if !of.title_display.is_empty() {
            labels.push(LabelDrawRequest {
                app_id: format!("__folder_title_{}", of.folder_id).into(),
                text: of.title_display.into(),
                center_x_px: (title_center_x_pts * scale) as f32,
                top_y_px: (title_top_pts * scale) as f32,
                max_width_px: ((pill.width - 28.0).max(80.0) * scale) as f32,
                font_size_px: title_font_px,
                alpha: pill_a,
                shadow_strength: 0.75,
                scale_factor: scale as f32,
                color: [255, 255, 255],
                bold: true,
                left_aligned: false,
            });
        }

        // Exact inline text caret measured directly via cosmic-text
        if of.caret_visible {
            let (full_w_px, pref_w_px) = self.labels.measure_prefix_width(
                of.title_display,
                of.caret_char_idx,
                title_font_px,
                true,
            );
            let full_w_pts = f64::from(full_w_px) / scale;
            let pref_w_pts = f64::from(pref_w_px) / scale;
            let caret_x = title_center_x_pts - full_w_pts * 0.5 + pref_w_pts;
            let caret_h = of.title_font_size * 1.15;
            let caret_y = pill.y + (pill.height - caret_h) * 0.5;
            let caret = Rect2::new(caret_x, caret_y, 2.2, caret_h);
            self.chrome_folder_back
                .cpu
                .push(ChromeInstance::new(ChromeKind::Caret, caret, pill_a));
        }
    }

    fn stage_search<'a>(
        &mut self,
        search: &SearchRenderState<'a>,
        base_grid: &BubbleGrid<'_>,
        l10n: L10n,
        vp_pts: Size2,
        scale: f64,
        labels: &mut Vec<LabelDrawRequest<'a>>,
    ) {
        // Reuse the nearer foreground bubble layer (idle whenever folders are closed).
        // Always stage bubbles first so on-page matches stay solid even when pill alpha approaches 0.
        let search_grid = BubbleGrid {
            in_folder: true,
            edit_alpha: 0.0,
            ..*base_grid
        };
        self.stage_bubbles(&search_grid, &search.bubbles, &[], labels);

        let p = search.progress;
        if p <= 0.002 {
            return;
        }

        // Subtle muted parent-folder subtitle below matched folder apps
        for (st, folder_name) in search.bubbles.iter().zip(&search.folder_names) {
            if let Some(folder_name) = *folder_name
                && st.label_alpha > 0.01
                && !st.is_launching
            {
                let tag_font = (search_grid.font_size * 0.78).max(10.0);
                let tag_top = st.screen_center.y
                    + st.radius * f64::from(st.scale * st.squash_y)
                    + search_grid.label_gap
                    + search_grid.font_size * 1.24;
                labels.push(LabelDrawRequest {
                    app_id: format!("__search_folder_{}", st.app_id).into(),
                    text: folder_name.into(),
                    center_x_px: (st.screen_center.x * scale) as f32,
                    top_y_px: (tag_top * scale) as f32,
                    max_width_px: (search_grid.label_width * scale) as f32,
                    font_size_px: (tag_font * scale) as f32,
                    alpha: st.label_alpha * 0.88,
                    shadow_strength: search_grid.settings.label_shadow_strength as f32 * 1.15,
                    scale_factor: scale as f32,
                    color: [212, 236, 255],
                    bold: false,
                    left_aligned: false,
                });
            }
        }

        // Top-center recessed PS Vita crystal search pill
        let mut pill = ChromeInstance::new(ChromeKind::Title, search.pill, p)
            .rounded((search.pill.height * 0.5) as f32)
            .hovered(search.pill_hovered);
        pill.params[2] = 1.0;
        self.chrome_front.cpu.push(pill);

        self.chrome_front.cpu.push(ChromeInstance::new(
            ChromeKind::SearchIcon,
            square(search.icon_center, search.icon_radius),
            p,
        ));
        self.chrome_front.cpu.push(
            ChromeInstance::new(
                ChromeKind::ClearButton,
                square(search.clear_center, search.clear_radius),
                p,
            )
            .hovered(search.clear_hovered),
        );

        let mut text_right_pts = search.text_right_x;
        if search.overflow_count > 0 {
            let badge_text = format!("+{}", search.overflow_count);
            let badge_font_pts = (search.font_size * 0.72).clamp(11.5, 16.0);
            let badge_font_px = (badge_font_pts * scale) as f32;
            let badge_max_px = (80.0 * scale) as f32;
            let badge_w_px = self.labels.cached_line_width(
                "__search_overflow",
                &badge_text,
                badge_font_px,
                badge_max_px,
                true,
            );
            let badge_w_pts = f64::from(badge_w_px) / scale;
            let badge_top_pts = search.pill.y + (search.pill.height - badge_font_pts * 1.24) * 0.5;
            let badge_cx_pts = text_right_pts - badge_w_pts * 0.5 - 2.0;
            text_right_pts = badge_cx_pts - badge_w_pts * 0.5 - 10.0;
            labels.push(LabelDrawRequest {
                app_id: "__search_overflow".into(),
                text: badge_text.into(),
                center_x_px: (badge_cx_pts * scale) as f32,
                top_y_px: (badge_top_pts * scale) as f32,
                max_width_px: badge_max_px,
                font_size_px: badge_font_px,
                alpha: p * 0.84,
                shadow_strength: 0.6,
                scale_factor: scale as f32,
                color: [198, 232, 255],
                bold: true,
                left_aligned: false,
            });
        }

        let font_px = (search.font_size * scale) as f32;
        let max_text_w_pts = (text_right_pts - search.text_left_x).max(40.0);
        let max_text_w_px = (max_text_w_pts * scale) as f32;
        let text_top_pts = search.pill.y + (search.pill.height - search.font_size * 1.24) * 0.5;
        let query_w_pts = if search.query.is_empty() {
            0.0
        } else {
            let w_px = self.labels.cached_line_width(
                "__search_query",
                search.query,
                font_px,
                max_text_w_px,
                true,
            );
            labels.push(LabelDrawRequest {
                app_id: "__search_query".into(),
                text: search.query.into(),
                center_x_px: (search.text_left_x * scale) as f32,
                top_y_px: (text_top_pts * scale) as f32,
                max_width_px: max_text_w_px,
                font_size_px: font_px,
                alpha: p,
                shadow_strength: 0.75,
                scale_factor: scale as f32,
                color: [255, 255, 255],
                bold: true,
                left_aligned: true,
            });
            f64::from(w_px) / scale
        };

        if search.caret_visible {
            let caret_h = search.font_size * 1.12;
            let caret = Rect2::new(
                search.text_left_x + query_w_pts + 2.0,
                search.pill.y + (search.pill.height - caret_h) * 0.5,
                2.2,
                caret_h,
            );
            self.chrome_front
                .cpu
                .push(ChromeInstance::new(ChromeKind::Caret, caret, p));
        }

        if search.bubbles.is_empty() && p > 0.02 {
            let empty_font_pts = (search.font_size * 0.96).clamp(15.0, 22.0);
            labels.push(LabelDrawRequest {
                app_id: "__search_empty".into(),
                text: l10n.search_no_matches().into(),
                center_x_px: (vp_pts.width * 0.5 * scale) as f32,
                top_y_px: ((vp_pts.height * 0.50 - empty_font_pts * 0.6) * scale) as f32,
                max_width_px: (vp_pts.width * 0.60 * scale) as f32,
                font_size_px: (empty_font_pts * scale) as f32,
                alpha: p * 0.78,
                shadow_strength: 0.70,
                scale_factor: scale as f32,
                color: [215, 236, 255],
                bold: false,
                left_aligned: false,
            });
        }
    }

    fn stage_menu<'a>(
        &mut self,
        menu: &'a ContextMenuState,
        l10n: L10n,
        vp_pts: Size2,
        scale: f64,
        labels: &mut Vec<LabelDrawRequest<'a>>,
    ) {
        let (card, row_h) =
            EditChromeMetrics::popup_menu_rect(menu.anchor_badge, menu.actions.len(), vp_pts);
        // Suppress underlying bubble labels occluded by the opaque frosted popup card
        let card_left_px = ((card.x - 4.0) * scale) as f32;
        let card_right_px = ((card.x + card.width + 4.0) * scale) as f32;
        let card_top_px = ((card.y - 4.0) * scale) as f32;
        let card_bot_px = ((card.y + card.height + 4.0) * scale) as f32;
        labels.retain(|req| {
            let est_half_w = (req.text.chars().count() as f32 * req.font_size_px * 0.34)
                .min(req.max_width_px * 0.5)
                .max(req.font_size_px);
            let l = req.center_x_px - est_half_w;
            let r = req.center_x_px + est_half_w;
            let t = req.top_y_px;
            let b = req.top_y_px + req.font_size_px * 1.45;
            r < card_left_px || l > card_right_px || b < card_top_px || t > card_bot_px
        });

        let pad = 12.0;
        let padded = Rect2::new(
            card.x - pad,
            card.y - pad,
            card.width + pad * 2.0,
            card.height + pad * 2.0,
        );
        self.chrome_front
            .cpu
            .push(ChromeInstance::new(ChromeKind::Menu, padded, 1.0).rounded(11.0));

        let menu_font_pts = (row_h * 0.42).clamp(13.5, 17.5);
        for (row_idx, action) in menu.actions.iter().enumerate() {
            let row_y = card.y + 8.0 + row_idx as f64 * row_h;
            let is_hov = menu.hovered_row == Some(row_idx);
            if is_hov {
                let row = Rect2::new(card.x + 6.0, row_y + 2.0, card.width - 12.0, row_h - 4.0);
                self.chrome_front.cpu.push(
                    ChromeInstance::new(ChromeKind::Selection, row, 1.0)
                        .rounded(7.0)
                        .hovered(true),
                );
            }

            let action_text = match action {
                ContextMenuAction::CreateFolder => l10n.action_create_folder(),
                ContextMenuAction::MoveToFolderMenu => l10n.action_move_to_folder(),
                ContextMenuAction::MoveToFolder { folder_name, .. } => folder_name.as_str(),
                ContextMenuAction::BackToRootMenu => l10n.action_back(),
                ContextMenuAction::OpenFolder => l10n.action_open_folder(),
                ContextMenuAction::RenameFolder => l10n.action_rename_folder(),
                ContextMenuAction::DeleteFolder => l10n.action_delete_folder(),
                ContextMenuAction::RemoveFromFolder => l10n.action_remove_from_folder(),
                ContextMenuAction::HideApp => l10n.action_hide_app(),
                ContextMenuAction::LaunchApp => l10n.action_launch_app(),
            };
            let text_top_pts = row_y + (row_h - menu_font_pts * 1.24) * 0.5;
            labels.push(LabelDrawRequest {
                app_id: format!("__ctx_row_{row_idx}").into(),
                text: action_text.into(),
                center_x_px: ((card.x + card.width * 0.5) * scale) as f32,
                top_y_px: (text_top_pts * scale) as f32,
                max_width_px: ((card.width - 20.0) * scale) as f32,
                font_size_px: (menu_font_pts * scale) as f32,
                alpha: 1.0,
                shadow_strength: if is_hov { 0.35 } else { 0.0 },
                scale_factor: scale as f32,
                color: if is_hov {
                    [255, 255, 255]
                } else {
                    [26, 36, 54]
                },
                bold: true,
                left_aligned: false,
            });
        }
    }

    fn stage_bubbles<'a>(
        &mut self,
        grid: &BubbleGrid<'_>,
        apps: &[BubbleRenderState<'a>],
        folders: &[FolderBubbleRenderState<'a>],
        labels: &mut Vec<LabelDrawRequest<'a>>,
    ) {
        // Keep member depth slices in front of home, leaving the nearest slices for the burst.
        let (shadows, bubbles, badges, far, depth) = if grid.in_folder {
            (
                &mut self.folder_shadows.cpu,
                &mut self.folder_members.cpu,
                &mut self.chrome_front.cpu,
                0.44,
                0.39,
            )
        } else {
            (
                &mut self.shadows.cpu,
                &mut self.bubbles.cpu,
                &mut self.chrome_home_badges.cpu,
                0.90,
                0.42,
            )
        };
        let span = depth / (apps.len() + folders.len()).max(1) as f32;
        let items = apps
            .iter()
            .map(|app| (app, None))
            .chain(folders.iter().map(|folder| (&folder.bubble, Some(folder))));

        for (index, (st, folder)) in items.enumerate() {
            if st.alpha <= 0.001 {
                continue;
            }
            let strength = if folder.is_some() {
                0.85
            } else if grid.in_folder {
                0.88
            } else {
                1.0
            };
            if let Some(shadow) = grid.shadow(st, strength) {
                shadows.push(shadow);
            }
            let transform = CoinTransform {
                center_px: [st.screen_center.x as f32, st.screen_center.y as f32],
                squash_xy: [st.squash_x, st.squash_y],
                radius_px: st.radius as f32,
                scale: st.scale,
                alpha: st.alpha,
                hover_glow: st.hover_glow,
                rot_x: st.rot_x,
                rot_y: st.rot_y,
                rot_z: st.rot_z,
                z_slice_base: far - (index + 1) as f32 * span,
                z_slice_width: span * 0.82,
                focus_ring: f32::from(st.is_focused),
            };
            if let Some(folder) = folder {
                let mut mini_layers = [0; 12];
                let count = folder.apps.len().min(MAX_FOLDER_ITEMS);
                for (slot, app) in mini_layers.iter_mut().zip(&folder.apps[..count]) {
                    *slot = self.icon_array.layer_for_app(&app.id);
                }
                self.folder_bubbles.cpu.push(FolderBubbleInstance {
                    transform,
                    merge_highlight: folder.merge_highlight,
                    mini_count: count as u32,
                    mini_layers,
                });
            } else {
                let icon_layer = self.icon_array.layer_for_app(st.app_id);
                if st.zoom_blur_amount > 0.02 {
                    push_burst_shells(
                        &mut self.bursts.cpu,
                        transform,
                        icon_layer,
                        st.zoom_blur_amount,
                    );
                } else {
                    bubbles.push(BubbleInstance {
                        transform,
                        icon_layer,
                        is_echo_shell: 0.0,
                    });
                }
            }

            if grid.edit_alpha > 0.01 && !st.is_launching {
                badges.push(grid.badge(st));
            }
            if st.label_alpha > 0.01 {
                labels.push(grid.label(st));
            }
        }
    }
}

fn push_burst_shells(
    bursts: &mut Vec<BubbleInstance>,
    base: CoinTransform,
    icon_layer: u32,
    blur: f32,
) {
    let shells = compute_echo_shells(base.scale, base.alpha, blur);
    let span = 0.034 / shells.len() as f32;
    for (index, shell) in shells.into_iter().enumerate() {
        if shell.alpha <= 0.001 {
            continue;
        }
        bursts.push(BubbleInstance {
            transform: CoinTransform {
                scale: shell.scale,
                alpha: shell.alpha,
                z_slice_base: 0.038 - (index + 1) as f32 * span,
                z_slice_width: span * 0.82,
                ..base
            },
            icon_layer,
            is_echo_shell: 1.0,
        });
    }
}
