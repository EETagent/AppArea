use super::step::{BREATH_AMPLITUDE, FLOAT_AMPLITUDE, VERTICAL_FLOAT};
use super::{BubbleBody, BubbleRenderState, VitaPhysicsEngine};
use crate::config::settings::VitaSettings;
use crate::config::{GridItem, MAX_FOLDER_ITEMS};
use crate::engine::animation::{
    LaunchAnimationPhase, build_launching_bubble_state, smootherstep, smoothstep,
};
use crate::engine::folder::{FolderBubbleRenderState, FrameRenderSnapshot, OpenFolderRenderState};
use crate::engine::layout::{EditChromeMetrics, FolderViewMetrics, Point2, Size2, VitaGridMetrics};
use crate::engine::search::{SearchRenderState, SearchViewMetrics};

impl BubbleRenderState<'_> {
    fn from_body(
        body: Option<&BubbleBody>,
        screen_center: Point2,
        radius: f64,
        float: f64,
        is_focused: bool,
        tilt: f32,
    ) -> Self {
        let squash = body.map_or(0.0, |b| b.squash);
        let squash_y = (1.0 + squash).max(0.74).sqrt() as f32;
        let scale = body.map_or(1.0, |b| b.scale.max(0.01) as f32);
        let mut label_anchor = Point2::new(
            screen_center.x,
            screen_center.y + radius * f64::from(scale * squash_y),
        );
        // Hold text at the slot during idle float and breathing. Ease back to the
        // moving rim for larger spring excursions, preserving any launch slide.
        if float > 0.0
            && let Some(b) = body
            && let Some(rest) = b.label_rest
        {
            let dx = b.pos[0] - rest.x;
            let dy = label_anchor.y - rest.y;
            let idle = float * (FLOAT_AMPLITUDE * VERTICAL_FLOAT + radius * BREATH_AMPLITUDE);
            let follow = smoothstep(idle, 2.0 * idle, dx.abs().max(dy.abs()));
            label_anchor.x -= dx * (1.0 - follow);
            label_anchor.y -= dy * (1.0 - follow);
        }
        let focus_glow = if is_focused { 0.72 } else { 0.0 };
        Self {
            screen_center,
            label_anchor,
            radius,
            scale,
            squash_x: 1.0 / squash_y,
            squash_y,
            hover_glow: body.map_or(0.0, |b| b.hover_glow as f32).max(focus_glow),
            rot_x: body.map_or(0.0, |b| b.rot_x as f32),
            rot_y: body.map_or(0.0, |b| b.rot_y as f32) + tilt,
            rot_z: body.map_or(0.0, |b| b.rot_z as f32),
            is_focused,
            ..Self::default()
        }
    }

    fn draw_order(&self) -> (bool, bool, usize) {
        (self.is_launching, self.is_dragging, self.global_index)
    }
}

impl VitaPhysicsEngine {
    /// Builds the back-to-front frame in logical points.
    #[must_use]
    pub fn build_frame_render_state(
        &self,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> FrameRenderSnapshot<'_> {
        self.frame_with_metrics(
            &VitaGridMetrics::new(viewport, settings),
            &FolderViewMetrics::new(viewport, settings),
            settings,
        )
    }

    pub(crate) fn frame_with_metrics(
        &self,
        metrics: &VitaGridMetrics,
        fm: &FolderViewMetrics,
        settings: &VitaSettings,
    ) -> FrameRenderSnapshot<'_> {
        if self.is_hidden || self.pending_dismiss_finish_frames > 0 {
            return FrameRenderSnapshot::default();
        }

        let viewport = metrics.viewport_size;
        let screen_center = Point2::new(viewport.width * 0.5, viewport.height * 0.5);

        let per_page = metrics.grid.items_per_page();
        let mut home_app_bubbles = Vec::new();
        let mut home_folder_bubbles = Vec::new();

        let mut other_fade = 1.0_f32;
        let mut other_slide_left_x = 0.0_f64;
        let mut other_tilt_kick_y = 0.0_f32;
        if let Some(launch) = &self.launch_state {
            match launch.phase {
                LaunchAnimationPhase::Spinning { elapsed, .. } => {
                    let speed = settings.open_speed.max(0.20);
                    let t = (elapsed / (0.26 / speed)).clamp(0.0, 1.0);
                    let ease_in = t * t;
                    other_fade = (1.0 - smoothstep(0.15, 1.0, t)) as f32;
                    other_slide_left_x = -viewport.width * 0.62 * ease_in;
                    other_tilt_kick_y = (-0.48 * ease_in) as f32;
                }
                _ => {
                    other_fade = 0.0;
                }
            }
        }

        let open_p = self
            .open_folder
            .as_ref()
            .map_or(0.0_f32, |o| o.progress.clamp(0.0, 1.0) as f32);
        let search_p = self.search.progress.clamp(0.0, 1.0) as f32;
        let search_eased = smootherstep(0.0, 1.0, f64::from(search_p)) as f32;
        let search_visible = self.search.visible_matches();
        let home_folder_fade = (1.0 - open_p * 1.35).clamp(0.0, 1.0) * (1.0 - search_eased);
        let home_label_folder_fade = (1.0 - open_p * 2.4).clamp(0.0, 1.0) * (1.0 - search_eased);

        let mut launching_rendered = false;

        if home_folder_fade > 0.002 || (search_p <= 0.002 && self.launch_state.is_some()) {
            // A launch may originate on any page, including a distant search result.
            let indices = if self.launch_state.is_some() {
                0..self.items.len()
            } else {
                self.nearby_items(metrics)
            };
            home_app_bubbles.reserve(indices.len().min(3 * per_page));
            for idx in indices {
                let item = &self.items[idx];
                let page = idx / per_page;
                let item_id = item.id();

                if search_p > 0.002 && search_visible.iter().any(|m| m.home_index == Some(idx)) {
                    continue;
                }

                if let Some(launch) = self.launch_state.as_ref().filter(|l| l.app_id == item_id) {
                    if let Some(state) = build_launching_bubble_state(
                        item_id,
                        idx,
                        page,
                        launch,
                        screen_center,
                        metrics,
                        settings,
                    ) {
                        home_app_bubbles.push(state);
                        launching_rendered = true;
                    }
                    continue;
                }

                let page_delta = page as f64 - self.scroll_offset;
                if page_delta.abs() > 1.40 || other_fade <= 0.002 || home_folder_fade <= 0.002 {
                    continue;
                }

                // Hide the closed folder orb while it has expanded into the giant sphere
                let is_this_open_folder = self
                    .open_folder
                    .as_ref()
                    .is_some_and(|o| o.folder_id == item_id);
                let closed_orb_fade = if is_this_open_folder {
                    (1.0 - open_p * 3.5).clamp(0.0, 1.0)
                } else {
                    home_folder_fade
                };
                if closed_orb_fade <= 0.002 {
                    continue;
                }

                let body = self.bodies.get(item_id);
                let enter_a = body.map_or(1.0, |b| b.enter_alpha as f32);
                if enter_a <= 0.005 {
                    continue;
                }

                let raw_pos = match body {
                    Some(b) if b.initialized => Point2::new(b.pos[0], b.pos[1]),
                    _ => {
                        let mut pos = metrics.geometry(idx).position;
                        pos.y += page_delta * metrics.page_pitch();
                        pos
                    }
                };
                let pos = Point2::new(raw_pos.x + other_slide_left_x, raw_pos.y);

                let cull_margin = metrics.bubble_radius * 3.0;
                if pos.y < -cull_margin
                    || pos.y > viewport.height + cull_margin
                    || pos.x < -cull_margin
                    || pos.x > viewport.width + cull_margin
                {
                    continue;
                }

                let is_drag = self.dragging_app_id.as_deref() == Some(item_id);
                let alpha = if self.is_dismissing {
                    body.map_or(0.0, |b| b.dismiss_alpha as f32)
                } else {
                    other_fade * enter_a * closed_orb_fade
                };
                if alpha <= 0.002 {
                    continue;
                }

                let label_launch_fade = if self.launch_state.is_some() {
                    (other_fade * 2.0 - 1.0).max(0.0)
                } else {
                    1.0
                };
                let label_dismiss_fade = if self.is_dismissing {
                    body.map_or(0.0, |b| b.dismiss_label_alpha as f32)
                } else {
                    1.0
                };
                let label_alpha = if settings.show_labels { 1.0 } else { 0.0 }
                    * if self.is_dismissing {
                        label_dismiss_fade
                    } else {
                        alpha * label_launch_fade * home_label_folder_fade
                    }
                    * if is_drag { 0.94 } else { 1.0 };

                let shadow_mult = if self.is_dismissing {
                    body.map_or(0.0, |b| b.dismiss_shadow_alpha as f32)
                } else if is_drag {
                    settings.drag_shadow_boost as f32
                } else {
                    1.0 + body.map_or(0.0, |b| b.hover_glow as f32) * 0.28
                };

                let is_focused = self.focused_index == Some(idx)
                    && !self.is_dismissing
                    && !self.is_folder_open();
                let bubble = BubbleRenderState {
                    app_id: item_id,
                    name: item.name(),
                    global_index: idx,
                    page,
                    alpha,
                    label_alpha,
                    shadow_boost: shadow_mult,
                    is_dragging: is_drag,
                    ..BubbleRenderState::from_body(
                        body,
                        pos,
                        metrics.bubble_radius,
                        settings.ambient_float_amount,
                        is_focused,
                        other_tilt_kick_y,
                    )
                };
                match item {
                    GridItem::App(_) => home_app_bubbles.push(bubble),
                    GridItem::Folder(folder) => {
                        let merge_highlight = if self.merge_target_id.as_deref() == Some(item_id) {
                            self.merge_preview_progress.max(0.35) as f32
                        } else {
                            0.0
                        };
                        home_folder_bubbles.push(FolderBubbleRenderState {
                            bubble,
                            merge_highlight,
                            apps: &folder.apps,
                        });
                    }
                }
            }
        }

        // Build Opened Folder Giant Crystal Sphere & 3-4-3 Member Bubbles
        let mut open_folder_render = None;
        if let Some(open) = &self.open_folder
            && let Some(folder) = self.find_folder(&open.folder_id)
        {
            let p = open.progress.clamp(0.0, 1.0);
            let sphere_fade = p as f32 * other_fade;
            let origin = self
                .bodies
                .get(&open.folder_id)
                .filter(|b| b.initialized)
                .map_or(open.origin_center, |b| Point2::new(b.pos[0], b.pos[1]));
            let sphere_center = Point2::new(
                origin.x + (fm.sphere_center.x - origin.x) * p,
                origin.y + (fm.sphere_center.y - origin.y) * p,
            );
            let sphere_radius = open.origin_radius + (fm.sphere_radius - open.origin_radius) * p;

            let mut members = Vec::with_capacity(folder.apps.len());

            for (slot, app) in folder.apps.iter().take(MAX_FOLDER_ITEMS).enumerate() {
                if let Some(launch) = self.launch_state.as_ref().filter(|l| l.app_id == app.id) {
                    let mut folder_metrics = *metrics;
                    folder_metrics.bubble_radius = fm.bubble_radius;
                    folder_metrics.bubble_diameter = fm.bubble_diameter;
                    if let Some(state) = build_launching_bubble_state(
                        &app.id,
                        slot,
                        0,
                        launch,
                        screen_center,
                        &folder_metrics,
                        settings,
                    ) {
                        members.push(state);
                        launching_rendered = true;
                    }
                    continue;
                }

                if sphere_fade <= 0.005 {
                    continue;
                }

                let body = self.bodies.get(&app.id);
                let pos = match body {
                    Some(b) if b.initialized => Point2::new(b.pos[0], b.pos[1]),
                    _ => fm.slot_position(slot).2,
                };
                let is_drag = self.dragging_app_id.as_deref() == Some(app.id.as_str());
                let member_alpha = (p as f32 * 1.4).clamp(0.0, 1.0) * other_fade;
                let label_a = if settings.show_labels {
                    ((p as f32 - 0.35) / 0.65).clamp(0.0, 1.0) * other_fade
                } else {
                    0.0
                };
                let is_focused = open.focused_member_idx == Some(slot) && !open.is_closing;
                let shadow_boost = if is_drag {
                    settings.drag_shadow_boost as f32
                } else {
                    1.0 + body.map_or(0.0, |b| b.hover_glow as f32) * 0.25
                };

                members.push(BubbleRenderState {
                    app_id: &app.id,
                    name: &app.name,
                    global_index: slot,
                    alpha: member_alpha,
                    label_alpha: label_a,
                    shadow_boost,
                    is_dragging: is_drag,
                    ..BubbleRenderState::from_body(
                        body,
                        pos,
                        fm.bubble_radius,
                        settings.ambient_float_amount,
                        is_focused,
                        other_tilt_kick_y,
                    )
                });
            }

            members.sort_by_key(BubbleRenderState::draw_order);

            let title_display = if open.is_editing_title {
                &open.title_draft
            } else {
                &folder.name
            };

            open_folder_render = Some(OpenFolderRenderState {
                folder_id: &open.folder_id,
                title_display,
                sphere_center,
                sphere_radius,
                progress: sphere_fade,
                title_pill: fm.title_pill,
                title_font_size: fm.title_font_size,
                title_hovered: open.title_hovered,
                is_editing_title: open.is_editing_title,
                caret_char_idx: open.caret_char_idx,
                caret_visible: open.caret_visible(),
                members,
            });
        }

        // Build Quick Fuzzy Search single-page centered honeycomb & crystal pill
        let mut search_render = None;
        if search_p > 0.002 {
            let sm = SearchViewMetrics::new(viewport, metrics);
            let vis_len = search_visible.len();
            let mut bubbles = Vec::with_capacity(vis_len);
            let mut folder_names = Vec::with_capacity(vis_len);
            let mut deferred_launch = None;

            for (slot, m) in search_visible.iter().enumerate() {
                if let Some(launch) = self.launch_state.as_ref().filter(|l| l.app_id == m.app.id) {
                    if let Some(state) = build_launching_bubble_state(
                        &m.app.id,
                        slot,
                        0,
                        launch,
                        screen_center,
                        metrics,
                        settings,
                    ) {
                        deferred_launch = Some(state);
                        launching_rendered = true;
                    }
                    continue;
                }

                // Top-level apps already on the visible home page stay continuously opaque across
                // search enter/exit transitions so they glide cleanly without fading out & popping.
                let on_current_home = m.home_index.is_some_and(|idx| {
                    ((idx / per_page) as f64 - self.scroll_offset).abs() <= 0.65
                });
                let item_alpha = if on_current_home {
                    other_fade
                } else {
                    search_eased * other_fade
                };
                if item_alpha <= 0.002 {
                    continue;
                }
                let body = self.bodies.get(&m.app.id);
                let raw_pos = match body {
                    Some(b) if b.initialized => Point2::new(b.pos[0], b.pos[1]),
                    _ => sm.slot_position(slot, vis_len, metrics).2,
                };
                let pos = Point2::new(raw_pos.x + other_slide_left_x, raw_pos.y);
                let label_a = if settings.show_labels {
                    item_alpha
                } else {
                    0.0
                };
                let is_focused = self.search.active && self.search.focused_idx == Some(slot);
                let shadow_boost = 1.0 + body.map_or(0.0, |b| b.hover_glow as f32) * 0.28;
                bubbles.push(BubbleRenderState {
                    app_id: &m.app.id,
                    name: &m.app.name,
                    global_index: slot,
                    alpha: item_alpha,
                    label_alpha: label_a,
                    shadow_boost,
                    ..BubbleRenderState::from_body(
                        body,
                        pos,
                        metrics.bubble_radius,
                        settings.ambient_float_amount,
                        is_focused,
                        other_tilt_kick_y,
                    )
                });
                folder_names.push(m.folder_name.as_deref());
            }
            if let Some(state) = deferred_launch {
                bubbles.push(state);
                folder_names.push(None);
            }

            search_render = Some(SearchRenderState {
                query: &self.search.query,
                progress: search_eased * other_fade,
                pill: sm.pill,
                icon_center: sm.icon_center,
                icon_radius: sm.icon_radius,
                clear_center: sm.clear_center,
                clear_radius: sm.clear_radius,
                text_left_x: sm.text_left_x,
                text_right_x: sm.text_right_x,
                font_size: sm.font_size,
                caret_visible: self.search.caret_visible(),
                pill_hovered: self.search.pill_hovered,
                clear_hovered: self.search.clear_hovered,
                overflow_count: self.search.overflow_count(),
                bubbles,
                folder_names,
            });
        }

        // Fallback if launching app wasn't matched (e.g. launched via context menu just as folder closed)
        if !launching_rendered
            && let Some(launch) = &self.launch_state
            && let Some(state) = build_launching_bubble_state(
                &launch.app_id,
                launch.app_index,
                0,
                launch,
                screen_center,
                metrics,
                settings,
            )
        {
            home_app_bubbles.push(state);
        }

        home_app_bubbles.sort_by_key(BubbleRenderState::draw_order);
        home_folder_bubbles.sort_by_key(|folder| folder.bubble.draw_order());

        let merge_preview = if self.merge_preview_progress > 0.01 {
            let chrome = EditChromeMetrics::new(viewport, metrics);
            let (_, edit_zoom) = chrome.home_slot_transform(
                Point2::new(metrics.center_x, metrics.center_y),
                0.0,
                metrics,
                f64::from(self.edit_mode_alpha),
            );
            Some((
                self.merge_preview_center,
                metrics.bubble_radius * edit_zoom * (1.26 + 0.16 * self.merge_preview_progress),
                self.merge_preview_progress as f32,
            ))
        } else {
            None
        };

        let back_button_alpha = if self.is_dismissing || self.launch_state.is_some() {
            0.0
        } else {
            self.edit_mode_alpha.max(open_p).max(search_eased) * self.ui_chrome_alpha
        };

        FrameRenderSnapshot {
            home_app_bubbles,
            home_folder_bubbles,
            open_folder: open_folder_render,
            search: search_render,
            merge_preview,
            edit_mode_alpha: self.edit_mode_alpha * self.ui_chrome_alpha * other_fade,
            back_button_alpha,
            back_btn_hovered: self.back_btn_hovered,
            theme_btn_hovered: self.theme_btn_hovered,
            new_folder_btn_hovered: self.new_folder_btn_hovered,
            hovered_ellipsis_id: self.hovered_ellipsis_id.as_deref(),
            context_menu: self.context_menu.as_ref(),
        }
    }

    /// Legacy flat render-state helper retained for existing unit tests & headless frame-invariance checks.
    #[must_use]
    pub fn build_render_states(
        &self,
        viewport: Size2,
        settings: &VitaSettings,
    ) -> Vec<BubbleRenderState<'_>> {
        self.build_frame_render_state(viewport, settings)
            .home_app_bubbles
    }
}
