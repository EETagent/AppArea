use std::f64::consts::PI;

use super::{BubbleBody, EngineEvent, SoundCue, VitaPhysicsEngine};
use crate::config::MAX_FOLDER_ITEMS;
use crate::config::settings::VitaSettings;
use crate::engine::animation::{
    LaunchAnimationPhase, LaunchAnimationState, smootherstep, solve_c1_settle_target,
};
use crate::engine::layout::{EditChromeMetrics, FolderViewMetrics, Point2, Size2, VitaGridMetrics};
use crate::engine::search::SearchViewMetrics;

const MAX_FRAME_DT: f64 = 0.033;
const MAX_SUBSTEP_DT: f64 = 1.0 / 240.0;
const APP_MERGE_DWELL_SECS: f64 = 0.24;
const APP_REORDER_DWELL_SECS: f64 = 0.11;
const FOLDER_REORDER_DWELL_SECS: f64 = 0.22;
const FOLDER_DRAG_OUT_DWELL_SECS: f64 = 0.18;

impl BubbleBody {
    // The tilt and squash springs respond to the change in velocity over this substep.
    fn follow(&mut self, target: [f64; 2], k: f64, c: f64, dt: f64) -> [f64; 2] {
        let acceleration = std::array::from_fn(|i| {
            self.vel[i] += ((target[i] - self.pos[i]) * k - self.vel[i] * c) * dt;
            self.pos[i] += self.vel[i] * dt;
            (self.vel[i] - self.prev_vel[i]) / dt
        });
        self.prev_vel = self.vel;
        acceleration
    }

    fn tilt(&mut self, target: [f64; 2], k: f64, c: f64, limit: f64, dt: f64) {
        self.rot_x_vel += ((target[0] - self.rot_x) * k - self.rot_x_vel * c) * dt;
        self.rot_x = (self.rot_x + self.rot_x_vel * dt).clamp(-limit, limit);
        self.rot_y_vel += ((target[1] - self.rot_y) * k - self.rot_y_vel * c) * dt;
        self.rot_y = (self.rot_y + self.rot_y_vel * dt).clamp(-limit, limit);
    }

    fn squash_toward(&mut self, target: f64, dt: f64) {
        let k = 330.0_f64;
        let c = 2.0 * k.sqrt() * 0.36;
        self.squash_vel += ((target - self.squash) * k - self.squash_vel * c) * dt;
        self.squash = (self.squash + self.squash_vel * dt).clamp(-0.22, 0.24);
    }

    fn drag(&mut self, center: Point2, scale: f64, settings: &VitaSettings, dt: f64) {
        let k = 620.0_f64;
        let acc = self.follow([center.x, center.y], k, 2.0 * k.sqrt() * 0.76, dt);
        self.scale_vel += ((scale - self.scale) * 340.0 - self.scale_vel * 23.0) * dt;
        self.scale += self.scale_vel * dt;

        let strength = settings.tilt_angle_strength;
        let pitch = ((-self.vel[1] * 0.00052 - acc[1] * 0.000_024) * strength).clamp(-0.66, 0.66);
        let yaw = ((self.vel[0] * 0.00052 + acc[0] * 0.000_024) * strength).clamp(-0.66, 0.66);
        let damping = (settings.wobble_damping.clamp(0.10, 0.90) * 1.1).max(0.32);
        let angular_k = 175.0_f64;
        self.tilt(
            [pitch, yaw],
            angular_k,
            2.0 * angular_k.sqrt() * damping,
            0.74,
            dt,
        );
        self.hover_glow += (1.0 - self.hover_glow) * (dt * 14.0).min(1.0);
    }
}

impl VitaPhysicsEngine {
    pub fn step(&mut self, raw_dt: f64, viewport: Size2, settings: &VitaSettings) {
        let clamped_dt = raw_dt.clamp(1.0 / 1000.0, MAX_FRAME_DT);

        // Handle single-frame transparent GPU flush before hiding window
        if self.pending_dismiss_finish_frames > 0 {
            self.pending_dismiss_finish_frames -= 1;
            self.background_alpha = 0.0;
            self.ui_chrome_alpha = 0.0;
            if self.pending_dismiss_finish_frames == 0 {
                let via_launch = self.dismissed_via_launch;
                self.is_hidden = true;
                self.is_dismissing = false;
                self.is_opening = false;
                self.launch_state = None;
                self.launching_app = None;
                self.open_folder = None;
                self.search.clear_immediate();
                self.edit_mode = false;
                self.edit_mode_alpha = 0.0;
                self.context_menu = None;
                self.flush_pending_rescan_if_idle();
                self.events
                    .push(EngineEvent::DismissComplete { via_launch });
            }
            return;
        }

        if self.is_hidden {
            self.background_alpha = 0.0;
            self.ui_chrome_alpha = 0.0;
            return;
        }

        let substeps = (clamped_dt / MAX_SUBSTEP_DT).ceil().max(1.0) as usize;
        let dt = clamped_dt / substeps as f64;
        let metrics = VitaGridMetrics::new(viewport, settings);
        let chrome = EditChromeMetrics::new(viewport, &metrics);
        let folder = FolderViewMetrics::new(viewport, settings);
        let dismiss_duration = (settings.background_fade_duration * 0.86).max(0.32);
        for _ in 0..substeps {
            self.step_interactions(dt, viewport, settings, &metrics, &chrome, &folder);
            self.step_presentation(dt, &metrics, settings, dismiss_duration);
            if self.pending_dismiss_finish_frames > 0 {
                break;
            }
            self.step_launch(dt, &metrics, settings);
            if self.pending_dismiss_finish_frames > 0 || self.is_hidden {
                break;
            }
            self.step_home(dt, &metrics, &chrome, settings, dismiss_duration);
            self.step_folder(dt, &folder, settings);
            self.step_search(dt, &metrics, settings);
        }
    }

    fn step_interactions(
        &mut self,
        dt: f64,
        viewport: Size2,
        settings: &VitaSettings,
        metrics: &VitaGridMetrics,
        chrome: &EditChromeMetrics,
        fm: &FolderViewMetrics,
    ) {
        self.elapsed_time += dt;
        if self.edge_flip_cooldown > 0.0 {
            self.edge_flip_cooldown -= dt;
        }

        // Crisp linear envelope for Quick Fuzzy Search (eased via smoothstep in frame.rs, zero long tail)
        let search_rate = if self.search.active && !self.is_dismissing {
            6.2
        } else {
            -6.8
        };
        self.search.progress = (self.search.progress + search_rate * dt).clamp(0.0, 1.0);
        if !self.search.is_visible() {
            if !self.search.matches.is_empty() || !self.search.query.is_empty() {
                self.search.clear_immediate();
            }
            if self.pending_rescan.is_some() {
                self.flush_pending_rescan_if_idle();
            }
        }
        if self.search.active {
            self.search.caret_blink_elapsed += dt;
        }

        // Smooth Edit Mode chrome fade
        let target_edit = if self.edit_mode && !self.is_dismissing && self.launch_state.is_none() {
            1.0_f32
        } else {
            0.0_f32
        };
        self.edit_mode_alpha += (target_edit - self.edit_mode_alpha) * (dt * 12.0).min(1.0) as f32;
        if (self.edit_mode_alpha - target_edit).abs() < 0.002 {
            self.edit_mode_alpha = target_edit;
        }

        // Smooth crystal halo around any locked folder or app merge target
        let merge_goal = if self.merge_target_id.is_some() {
            1.0
        } else {
            0.0
        };
        self.merge_preview_progress +=
            (merge_goal - self.merge_preview_progress) * (dt * 16.0).min(1.0);
        if let Some(tid) = self.merge_target_id.as_deref()
            && let Some(body) = self.bodies.get(tid)
            && body.initialized
        {
            self.merge_preview_center = Point2::new(body.pos[0], body.pos[1]);
        }

        let drag_vel_decay = (-18.0 * dt).exp();
        self.drag_vel[0] *= drag_vel_decay;
        self.drag_vel[1] *= drag_vel_decay;

        // Advance asymmetric app-on-app hold dwell OR folder-safe gap reorder dwell
        if let Some(drag_id) = self.dragging_app_id.as_deref()
            && self.dragging_from_folder.is_none()
            && self.merge_target_id.is_none()
        {
            if let Some(target_id) = self.pending_app_merge_id.as_deref() {
                if self.drag_vel[0].hypot(self.drag_vel[1]) < 260.0 {
                    self.pending_app_merge_elapsed += dt;
                    if self.pending_app_merge_elapsed >= APP_MERGE_DWELL_SECS {
                        self.merge_target_id = Some(target_id.to_owned());
                        self.pending_app_merge_id = None;
                        self.pending_app_merge_elapsed = 0.0;
                        self.pending_reorder_idx = None;
                        self.pending_reorder_elapsed = 0.0;
                        self.events.push(EngineEvent::Sound(SoundCue::HoverTick));
                    }
                }
            } else if let Some(target_idx) = self.pending_reorder_idx
                && let Some(target_item) = self.items.get(target_idx)
            {
                let dragged_center = self.dragged_bubble_center(self.drag_current_pointer);
                if self.is_approaching_accepting_folder(target_idx, dragged_center, metrics, chrome)
                {
                    self.pending_reorder_elapsed = 0.0;
                } else {
                    let dwell = if Self::is_accepting_folder(target_item) {
                        FOLDER_REORDER_DWELL_SECS
                    } else {
                        APP_REORDER_DWELL_SECS
                    };
                    self.pending_reorder_elapsed += dt;
                    if self.pending_reorder_elapsed >= dwell {
                        if let Some(cur_idx) = self.items.iter().position(|it| it.id() == drag_id)
                            && target_idx < self.items.len()
                            && target_idx != cur_idx
                        {
                            let moved = self.items.remove(cur_idx);
                            self.items.insert(target_idx, moved);
                            self.emit_layout_changed();
                        }
                        self.pending_reorder_idx = None;
                        self.pending_reorder_elapsed = 0.0;
                    }
                }
            }
        }

        // Only copy the drag ID when the dwell actually commits a removal.
        if self.dragging_app_id.is_some() && self.dragging_from_folder.is_some() {
            let dragged_center = self.dragged_bubble_center(self.drag_current_pointer);
            if fm.is_inside_sphere(dragged_center) {
                self.drag_outside_folder_elapsed = 0.0;
            } else {
                self.drag_outside_folder_elapsed += dt;
                if self.drag_outside_folder_elapsed >= FOLDER_DRAG_OUT_DWELL_SECS
                    && let Some(drag_id) = self.dragging_app_id.clone()
                    && let Some(folder_id) = self.dragging_from_folder.take()
                {
                    self.drag_outside_folder_elapsed = 0.0;
                    let _ =
                        self.remove_app_from_folder(&folder_id, &drag_id, true, viewport, settings);
                    if self.is_folder_open() {
                        self.close_open_folder();
                    }
                }
            }
        }

        // Advance opened folder crystal sphere spring & inline title caret blink
        if let Some(mut open) = self.open_folder.take() {
            if open.is_editing_title {
                open.caret_blink_elapsed += dt;
            }
            let target = if open.is_closing { 0.0 } else { 1.0 };
            let k: f64 = if open.is_closing { 260.0 } else { 215.0 };
            let c = 2.0 * k.sqrt() * if open.is_closing { 0.86 } else { 0.78 };
            let acc = (target - open.progress) * k - open.progress_vel * c;
            open.progress_vel += acc * dt;
            open.progress = (open.progress + open.progress_vel * dt).clamp(0.0, 1.08);

            let finished_closing = open.is_closing && open.progress <= 0.015;
            if finished_closing {
                if let Some(body) = self.bodies.get_mut(&open.folder_id) {
                    body.squash_vel -= 3.2 * settings.jelly_squash_strength;
                    body.scale_vel -= 0.9;
                }
            } else {
                if !open.is_closing
                    && (open.progress - 1.0).abs() < 0.001
                    && open.progress_vel.abs() < 0.005
                {
                    open.progress = 1.0;
                    open.progress_vel = 0.0;
                }
                self.open_folder = Some(open);
            }
        }

        let vel_decay = 0.001_f64.powf(dt);
        self.pointer_velocity[0] *= vel_decay;
        self.pointer_velocity[1] *= vel_decay;

        self.ripples.retain_mut(|ripple| {
            ripple.elapsed += dt;
            ripple.elapsed < ripple.duration
        });

        // Virtual gyroscope smoothing from active pointer/touch
        let target_gyro = if let Some(ptr) = self.pointer_location
            && viewport.width > 1.0
            && viewport.height > 1.0
        {
            [
                ((ptr.x / viewport.width) * 2.0 - 1.0).clamp(-1.0, 1.0),
                ((ptr.y / viewport.height) * 2.0 - 1.0).clamp(-1.0, 1.0),
            ]
        } else {
            [0.0, 0.0]
        };
        let gyro_k = (dt * 6.5).min(1.0);
        self.gyro_smooth[0] += (target_gyro[0] - self.gyro_smooth[0]) * gyro_k;
        self.gyro_smooth[1] += (target_gyro[1] - self.gyro_smooth[1]) * gyro_k;
        self.gyro_offset = [self.gyro_smooth[0] as f32, self.gyro_smooth[1] as f32];
    }

    fn step_presentation(
        &mut self,
        dt: f64,
        metrics: &VitaGridMetrics,
        settings: &VitaSettings,
        dismiss_duration: f64,
    ) {
        let max_page_idx = metrics.page_count(self.items.len()).saturating_sub(1);
        if self.current_page > max_page_idx {
            self.current_page = max_page_idx;
        }
        let max_page = max_page_idx as f64;

        // 1. Page scroll spring
        if !self.is_actively_scrolling && self.launch_state.is_none() && !self.is_dismissing {
            let target_page = (self.current_page as f64).clamp(0.0, max_page);
            let k = settings.page_snap_stiffness;
            let c = 2.0 * k.sqrt() * 0.80;
            let disp = self.scroll_offset - target_page;
            let acc = -k * disp - c * self.scroll_velocity;
            self.scroll_velocity += acc * dt;
            self.scroll_offset += self.scroll_velocity * dt;

            if disp.abs() < 0.0004 && self.scroll_velocity.abs() < 0.0018 {
                self.scroll_offset = target_page;
                self.scroll_velocity = 0.0;
            }
        }

        // Entrance and dismissal envelopes
        if self.is_opening {
            self.open_elapsed += dt * settings.enter_speed;
            let fade_in_dur = (settings.background_fade_duration * 0.45).max(0.14);
            let t = (self.open_elapsed / fade_in_dur).min(1.0);
            let ease_out = 1.0 - (1.0 - t).powf(2.35);
            let blended = self.open_start_bg_alpha + (1.0 - self.open_start_bg_alpha) * ease_out;
            self.background_alpha = blended as f32;
            self.ui_chrome_alpha = self.background_alpha;
            if self.open_elapsed >= 0.95 {
                self.is_opening = false;
                self.background_alpha = 1.0;
                self.ui_chrome_alpha = 1.0;
            }
        } else if self.is_dismissing {
            self.dismiss_elapsed += dt;
            let t = (self.dismiss_elapsed / dismiss_duration).clamp(0.0, 1.0);
            let bg_progress = ((t - 0.04) / 0.96).clamp(0.0, 1.0);
            self.background_alpha =
                (self.dismiss_start_bg_alpha * (1.0 - smootherstep(0.0, 1.0, bg_progress))) as f32;
            self.ui_chrome_alpha =
                (self.dismiss_start_bg_alpha * (1.0 - smootherstep(0.0, 0.55, t))) as f32;
            if t >= 1.0 {
                self.background_alpha = 0.0;
                self.ui_chrome_alpha = 0.0;
                self.pending_dismiss_finish_frames = 1;
            }
        }
    }

    fn step_launch(&mut self, dt: f64, metrics: &VitaGridMetrics, settings: &VitaSettings) {
        let viewport = metrics.viewport_size;
        if let Some(mut launch) = self.launch_state.take() {
            let speed = settings.open_speed.max(0.20);
            let bg_fade_dur = settings.background_fade_duration.max(0.14);
            let two_pi = PI * 2.0;
            let cruise_vel = two_pi * (1.45 * (speed * 0.85).clamp(0.75, 1.35));

            match launch.phase {
                LaunchAnimationPhase::Idle | LaunchAnimationPhase::Finished => {}

                LaunchAnimationPhase::Spinning { elapsed, duration } => {
                    let next = elapsed + dt;
                    let safe_dur = duration.max(0.001);
                    let spins = f64::from(settings.open_spins.max(1));

                    if launch.uses_readiness_sync {
                        launch.spin_angular_vel +=
                            (cruise_vel - launch.spin_angular_vel) * (dt * 4.2).min(1.0);
                        launch.spin_angle += launch.spin_angular_vel * dt;
                    } else {
                        let p = (next / safe_dur).clamp(0.0, 1.0);
                        let prev_p = (elapsed / safe_dur).clamp(0.0, 1.0);
                        let prev_angle = spins * two_pi * (1.0 - (1.0 - prev_p).powf(2.15));
                        let next_angle = spins * two_pi * (1.0 - (1.0 - p).powf(2.15));
                        launch.spin_angle = next_angle;
                        launch.spin_angular_vel = (next_angle - prev_angle) / dt.max(1.0 / 240.0);
                    }

                    if next >= duration {
                        if !launch.uses_readiness_sync {
                            self.enter_post_spin_phase(&mut launch, speed, settings);
                        } else if launch.is_target_app_ready {
                            let min_total = spins * two_pi;
                            let (target_angle, settle_dur) = solve_c1_settle_target(
                                launch.spin_angle,
                                launch.spin_angular_vel,
                                min_total,
                            );
                            launch.phase = LaunchAnimationPhase::SettlingSpin {
                                elapsed: 0.0,
                                duration: settle_dur,
                                start_angle: launch.spin_angle,
                                target_angle,
                            };
                        } else {
                            launch.phase = LaunchAnimationPhase::WaitingSpin {
                                elapsed: 0.0,
                                angle: launch.spin_angle,
                                angular_velocity: launch.spin_angular_vel.max(cruise_vel * 0.75),
                                next_pulse_at: 0.95,
                            };
                        }
                    } else {
                        launch.phase = LaunchAnimationPhase::Spinning {
                            elapsed: next,
                            duration,
                        };
                    }
                }

                LaunchAnimationPhase::WaitingSpin {
                    elapsed,
                    angle,
                    angular_velocity,
                    mut next_pulse_at,
                } => {
                    let next_elapsed = elapsed + dt;
                    let smooth_vel =
                        angular_velocity + (cruise_vel - angular_velocity) * (dt * 3.5).min(1.0);
                    let next_angle = angle + smooth_vel * dt;
                    launch.spin_angle = next_angle;
                    launch.spin_angular_vel = smooth_vel;

                    if next_elapsed >= next_pulse_at {
                        next_pulse_at = next_elapsed + 1.05;
                        self.spawn_ripple(
                            Point2::new(viewport.width * 0.5, viewport.height * 0.5),
                            metrics.bubble_radius * 0.95,
                            metrics.bubble_radius * 3.1,
                            0.85,
                            0.48,
                        );
                    }

                    if launch.is_target_app_ready
                        || next_elapsed >= settings.cold_launch_timeout_secs
                    {
                        let (target_angle, settle_dur) =
                            solve_c1_settle_target(next_angle, smooth_vel, 0.0);
                        launch.phase = LaunchAnimationPhase::SettlingSpin {
                            elapsed: 0.0,
                            duration: settle_dur,
                            start_angle: next_angle,
                            target_angle,
                        };
                    } else {
                        launch.phase = LaunchAnimationPhase::WaitingSpin {
                            elapsed: next_elapsed,
                            angle: next_angle,
                            angular_velocity: smooth_vel,
                            next_pulse_at,
                        };
                    }
                }

                LaunchAnimationPhase::SettlingSpin {
                    elapsed,
                    duration,
                    start_angle,
                    target_angle,
                } => {
                    let next = elapsed + dt;
                    let p = (next / duration.max(0.001)).clamp(0.0, 1.0);
                    let ease = 1.0 - (1.0 - p) * (1.0 - p);
                    launch.spin_angle = start_angle + (target_angle - start_angle) * ease;
                    if next >= duration {
                        launch.spin_angle = target_angle;
                        self.enter_post_spin_phase(&mut launch, speed, settings);
                    } else {
                        launch.phase = LaunchAnimationPhase::SettlingSpin {
                            elapsed: next,
                            duration,
                            start_angle,
                            target_angle,
                        };
                    }
                }

                LaunchAnimationPhase::WindUp { elapsed, duration } => {
                    let next = elapsed + dt;
                    if next >= duration {
                        self.begin_fly_out(&mut launch, speed);
                    } else {
                        launch.phase = LaunchAnimationPhase::WindUp {
                            elapsed: next,
                            duration,
                        };
                    }
                }

                LaunchAnimationPhase::FlyOut { elapsed, duration } => {
                    let next = elapsed + dt;
                    let progress = (next / duration.max(0.001)).min(1.0);
                    if progress >= settings.fly_out_fade_start * 0.52 {
                        launch.bg_fade_started = true;
                    }
                    if next >= duration {
                        launch.bg_fade_started = true;
                        launch.phase = LaunchAnimationPhase::FadingOutBackground {
                            elapsed: 0.0,
                            duration: bg_fade_dur,
                        };
                    } else {
                        launch.phase = LaunchAnimationPhase::FlyOut {
                            elapsed: next,
                            duration,
                        };
                    }
                }

                LaunchAnimationPhase::FadingOutBackground { .. } => {
                    launch.bg_fade_started = true;
                }
            }

            if launch.bg_fade_started {
                launch.bg_fade_elapsed += dt;
                let bg_t = (launch.bg_fade_elapsed / bg_fade_dur).min(1.0);
                self.background_alpha = (1.0 - smootherstep(0.0, 1.0, bg_t)) as f32;
            }
            self.ui_chrome_alpha = (self.ui_chrome_alpha - (dt * 6.5 * speed) as f32).max(0.0);

            let is_bubble_done = matches!(
                launch.phase,
                LaunchAnimationPhase::FadingOutBackground { .. } | LaunchAnimationPhase::Finished
            );

            if is_bubble_done && self.background_alpha <= 0.001 {
                self.background_alpha = 0.0;
                self.ui_chrome_alpha = 0.0;
                self.dismissed_via_launch = true;
                launch.phase = LaunchAnimationPhase::Finished;
                self.pending_dismiss_finish_frames = 1;
            }
            self.launch_state = Some(launch);
        }
    }

    fn step_home(
        &mut self,
        dt: f64,
        metrics: &VitaGridMetrics,
        chrome_metrics: &EditChromeMetrics,
        settings: &VitaSettings,
        dismiss_duration: f64,
    ) {
        // Skip hidden home-grid springs at 240Hz once search has fully faded in.
        if self.search.active && self.search.progress >= 0.999 {
            return;
        }
        let viewport = metrics.viewport_size;
        let enter_k = settings.enter_spring_stiffness;
        let enter_damp = settings.enter_overshoot_damping;
        let follow_k = settings.bubble_follow_stiffness;
        let follow_damp = settings.bubble_follow_damping;
        let inertia_strength = settings.scroll_inertia_strength;
        let tilt_strength = settings.tilt_angle_strength;
        let wobble_damp_ratio = settings.wobble_damping.clamp(0.10, 0.90);
        let hover_wobble = settings.hover_wobble_strength;
        let ambient_amp = settings.ambient_float_amount * 3.8;
        let hover_strength = settings.hover_magnetic_strength;
        let jelly_strength = settings.jelly_squash_strength;
        let ripple_push_strength = settings.neighbor_ripple_push;
        let cascade_strength = settings.row_cascade_lag;
        let gyro_strength = settings.gyro_parallax_strength;

        let ang_k = 148.0_f64;
        let ang_c = 2.0 * ang_k.sqrt() * wobble_damp_ratio;

        let drag_center = self.dragged_bubble_center(self.drag_current_pointer);
        let active_source = self
            .dragging_app_id
            .as_deref()
            .or_else(|| {
                self.hovered_app_id
                    .as_deref()
                    .filter(|_| self.hover_enabled)
            })
            .and_then(|id| self.bodies.get(id).map(|body| (id, body.pos)));

        let folder_is_open = self.is_folder_open();
        let dragged_is_app = self.dragging_app_id.as_deref().is_some_and(|id| {
            self.items
                .iter()
                .any(|it| it.as_app().is_some_and(|a| a.id == id))
        });
        let num_rows = metrics.grid.num_rows().max(1);
        let center_pt = [metrics.center_x, metrics.center_y];
        let edit_a = f64::from(self.edit_mode_alpha);

        let search_active = self.search.active;
        for (idx, item) in self.items.iter().enumerate() {
            let item_id = item.id();
            if search_active
                && self
                    .search
                    .visible_matches()
                    .iter()
                    .any(|m| m.app.id == item_id)
            {
                continue;
            }
            let geom = metrics.geometry(idx);
            let page_delta = geom.page as f64 - self.scroll_offset;
            let page_pitch = metrics.page_pitch()
                + (chrome_metrics.edit_page_pitch() - metrics.page_pitch()) * edit_a;
            let (slot_pt, edit_zoom) =
                chrome_metrics.home_slot_transform(geom.position, page_delta, metrics, edit_a);

            let gyro_shift = [
                -self.gyro_smooth[0] * 10.0 * gyro_strength,
                -self.gyro_smooth[1] * 7.5 * gyro_strength,
            ];
            let base_target = [slot_pt.x + gyro_shift[0], slot_pt.y + gyro_shift[1]];

            let Some(body) = self.bodies.get_mut(item_id) else {
                continue;
            };

            if !body.initialized {
                body.pos = base_target;
                body.vel = [0.0, 0.0];
                body.prev_vel = [0.0, 0.0];
                body.scale = 1.0;
                body.scale_vel = 0.0;
                body.squash = 0.0;
                body.squash_vel = 0.0;
                body.hover_glow = 0.0;
                body.enter_alpha = 1.0;
                body.initialized = true;
            }

            if self.is_dismissing {
                let from_center = [
                    body.dismiss_start_pos[0] - center_pt[0],
                    body.dismiss_start_pos[1] - center_pt[1],
                ];
                let max_dist = (viewport.width * 0.48)
                    .hypot(viewport.height * 0.48)
                    .max(1.0);
                let len = from_center[0].hypot(from_center[1]);
                let radial_norm = (len / max_dist).clamp(0.0, 1.0);
                let radial_dir = if len > 1.0 {
                    [from_center[0] / len, from_center[1] / len]
                } else {
                    [0.0, -1.0]
                };

                let stagger = (1.0 - radial_norm) * 0.055;
                let local_dur = (dismiss_duration - stagger).max(0.16);
                let p = ((self.dismiss_elapsed - stagger) / local_dur).clamp(0.0, 1.0);
                let zoom_ease = p.powf(1.95);

                body.pos = [
                    center_pt[0] + from_center[0] * (1.0 + 1.18 * zoom_ease),
                    center_pt[1] + from_center[1] * (1.0 + 1.18 * zoom_ease),
                ];
                body.scale = body.dismiss_start_scale * (1.0 + 1.08 * zoom_ease);
                body.vel = [0.0, 0.0];
                body.scale_vel = 0.0;

                let tilt_ease = smootherstep(0.0, 0.85, p);
                body.rot_x = body.dismiss_start_rot_x
                    + (-radial_dir[1] * 0.22 - body.dismiss_start_rot_x) * tilt_ease;
                body.rot_y = body.dismiss_start_rot_y
                    + (radial_dir[0] * 0.22 - body.dismiss_start_rot_y) * tilt_ease;
                body.rot_z *= (1.0 - dt * 10.0).max(0.0);
                body.rot_x_vel = 0.0;
                body.rot_y_vel = 0.0;
                body.rot_z_vel = 0.0;
                body.squash *= (1.0 - dt * 12.0).max(0.0);
                body.squash_vel = 0.0;
                body.hover_glow *= (1.0 - dt * 14.0).max(0.0);

                body.dismiss_label_alpha = 1.0 - smootherstep(0.0, 0.34, p);
                body.dismiss_shadow_alpha = 1.0 - smootherstep(0.0, 0.44, p);
                body.dismiss_alpha = (1.0 - smootherstep(0.06, 0.88, p)) * body.enter_alpha;
                continue;
            }

            if self.dragging_app_id.as_deref() == Some(item_id) {
                let (effective_center, lifted_scale) = if self.merge_target_id.is_some() {
                    (
                        Point2::new(
                            drag_center.x + (self.merge_preview_center.x - drag_center.x) * 0.24,
                            drag_center.y + (self.merge_preview_center.y - drag_center.y) * 0.24,
                        ),
                        0.80 * edit_zoom,
                    )
                } else {
                    (
                        drag_center,
                        (if self.dragging_via_touch { 1.14 } else { 1.18 }) * edit_zoom,
                    )
                };
                body.drag(effective_center, lifted_scale, settings, dt);
                let drag_target_rot_z = (body.vel[0] * 0.00010 * tilt_strength).clamp(-0.14, 0.14);
                body.rot_z_vel +=
                    ((drag_target_rot_z - body.rot_z) * 160.0 - body.rot_z_vel * 12.0) * dt;
                body.rot_z = (body.rot_z + body.rot_z_vel * dt).clamp(-0.18, 0.18);

                let drag_stretch =
                    ((body.vel[1].abs() - body.vel[0].abs()) * 0.00014 * jelly_strength)
                        .clamp(-0.14, 0.14);
                let q_acc = (drag_stretch - body.squash) * 340.0 - body.squash_vel * 13.5;
                body.squash_vel += q_acc * dt;
                body.squash += body.squash_vel * dt;
                body.enter_alpha = 1.0;
                continue;
            }

            // 1. Multi-harmonic organic Lissajous buoyancy
            let t_phase = self.elapsed_time + body.phase_offset;
            let float_x =
                ((t_phase * 1.18).sin() * 0.68 + (t_phase * 0.63 + 1.4).sin() * 0.32) * ambient_amp;
            let float_y = ((t_phase * 0.96 + 0.5).cos() * 0.70 + (t_phase * 1.52).sin() * 0.30)
                * ambient_amp
                * 1.18;
            let breath_scale = 1.0 + (t_phase * 1.35).sin() * 0.015 * settings.ambient_float_amount;
            let idle_rock_x = (t_phase * 0.92 + 0.4).sin() * 0.036 * settings.ambient_float_amount;
            let idle_rock_y = (t_phase * 0.78 + 1.1).cos() * 0.036 * settings.ambient_float_amount;
            let idle_roll_z = (t_phase * 0.85).sin() * 0.015 * settings.ambient_float_amount;

            // 2. Hover magnetic lift / Merge-target swell / Touch press highlight
            let mut hover_offset = [0.0, 0.0];
            let mut target_scale = breath_scale * edit_zoom;
            let mut target_rot_x = idle_rock_x - self.gyro_smooth[1] * 0.08 * gyro_strength;
            let mut target_rot_y = idle_rock_y + self.gyro_smooth[0] * 0.10 * gyro_strength;
            let mut target_hover_glow = 0.0;

            let is_merge_target = self.merge_target_id.as_deref() == Some(item_id);
            let is_pressed_this = self.pressed_app_id.as_deref() == Some(item_id);
            if is_merge_target {
                target_scale = 1.18 * edit_zoom;
                target_hover_glow = 1.0;
                hover_offset = [
                    ((drag_center.x - base_target[0]) * 0.14).clamp(-12.0, 12.0),
                    ((drag_center.y - base_target[1]) * 0.14).clamp(-12.0, 12.0),
                ];
            } else if is_pressed_this
                && self.launch_state.is_none()
                && !self.is_opening
                && !folder_is_open
            {
                target_scale = (if self.hover_enabled { 1.10 } else { 0.94 }) * edit_zoom;
                target_hover_glow = 0.95;
            } else if self.hover_enabled
                && !folder_is_open
                && self.context_menu.is_none()
                && let Some(ptr) = self.pointer_location
                && page_delta.abs() < 0.65
                && self.launch_state.is_none()
                && !self.is_opening
            {
                let dx = ptr.x - base_target[0];
                let dy = ptr.y - base_target[1];
                let dist = dx.hypot(dy);
                let influence_r = metrics.bubble_radius * 2.45;
                if dist < influence_r && dist > 0.001 {
                    let w = (1.0 - dist / influence_r).powf(1.85) * hover_strength;
                    hover_offset = [dx * 0.075 * w, dy * 0.075 * w];
                    let is_direct = self.hovered_app_id.as_deref() == Some(item_id)
                        || dist < metrics.bubble_radius * 1.14;
                    if is_direct {
                        target_scale = breath_scale * edit_zoom * (1.0 + 0.085 * hover_strength);
                        target_hover_glow = 1.0;
                        let inv_r = 1.0 / metrics.bubble_radius.max(1.0);
                        let rel_x = (dx * inv_r).clamp(-1.0, 1.0);
                        let rel_y = (dy * inv_r).clamp(-1.0, 1.0);
                        let alive_x = (self.elapsed_time * 3.4 + body.phase_offset).sin()
                            * 0.026
                            * hover_wobble;
                        let alive_y = (self.elapsed_time * 2.9 + body.phase_offset).cos()
                            * 0.026
                            * hover_wobble;
                        target_rot_y += rel_x * 0.28 * hover_wobble + alive_y;
                        target_rot_x += -rel_y * 0.28 * hover_wobble + alive_x;
                    } else {
                        target_hover_glow = w * 0.24;
                        let inv_r = 1.0 / metrics.bubble_radius.max(1.0);
                        target_rot_y += (dx * inv_r * 0.12 * w * hover_wobble).clamp(-0.18, 0.18);
                        target_rot_x += (-dy * inv_r * 0.12 * w * hover_wobble).clamp(-0.18, 0.18);
                    }
                }
            }

            // 3. Buoyant neighbor water-repulsion ripple (suppressed on merge targets & accepting folders so they never dodge!)
            let hold_steady_for_merge = is_merge_target
                || (dragged_is_app
                    && (Self::is_accepting_folder(item)
                        || self.pending_app_merge_id.as_deref() == Some(item_id)));
            let mut neighbor_push = [0.0, 0.0];
            if !hold_steady_for_merge
                && !folder_is_open
                && let Some((src_id, src_pos)) = active_source
                && src_id != item_id
                && ripple_push_strength > 0.01
                && page_delta.abs() < 0.7
            {
                let away = [base_target[0] - src_pos[0], base_target[1] - src_pos[1]];
                let dist = away[0].hypot(away[1]);
                let push_radius = metrics.col_pitch
                    * if self.dragging_app_id.is_some() {
                        1.85
                    } else {
                        1.45
                    };
                if dist > 1.0 && dist < push_radius {
                    let falloff = (1.0 - dist / push_radius).powi(2);
                    let mag = (if self.dragging_app_id.is_some() {
                        22.0
                    } else {
                        10.0
                    }) * falloff
                        * ripple_push_strength;
                    let dir = [away[0] / dist, away[1] / dist];
                    neighbor_push = [dir[0] * mag, dir[1] * mag];
                    target_rot_y += dir[0] * 0.22 * falloff * ripple_push_strength;
                    target_rot_x -= dir[1] * 0.22 * falloff * ripple_push_strength;
                }
            }

            // 4. Row-staggered cascade lag
            let row_norm = geom.row as f64 / (num_rows.saturating_sub(1).max(1)) as f64;
            let directional_row = if self.scroll_velocity >= 0.0 {
                row_norm
            } else {
                1.0 - row_norm
            };
            let tight_weight = 0.94 + (body.inertia_weight - 0.72) * 0.22;
            let cascade_factor = 0.80 + directional_row * 0.36 * cascade_strength;
            let lag_y = -self.scroll_velocity
                * page_pitch
                * 0.024
                * inertia_strength
                * tight_weight
                * cascade_factor;

            let (target, desired_scale) = if self.is_opening {
                let dist_from_center =
                    (geom.position.x - center_pt[0]).hypot(geom.position.y - center_pt[1]);
                let max_dist = (viewport.width * 0.45)
                    .hypot(viewport.height * 0.45)
                    .max(1.0);
                // Center-out radial delay
                let stagger_delay =
                    (dist_from_center / max_dist) * 0.15 / settings.enter_speed.max(0.25);

                if self.open_elapsed >= stagger_delay {
                    body.enter_alpha =
                        (body.enter_alpha + dt * 15.0 * settings.enter_speed).min(1.0);
                    (
                        [base_target[0] + float_x, base_target[1] + float_y],
                        target_scale,
                    )
                } else {
                    body.enter_alpha = 0.0;
                    (body.pos, 2.85)
                }
            } else {
                body.enter_alpha = 1.0;
                (
                    [
                        base_target[0] + float_x + hover_offset[0] + neighbor_push[0],
                        base_target[1] + float_y + lag_y + hover_offset[1] + neighbor_push[1],
                    ],
                    target_scale,
                )
            };

            let k = if self.is_opening {
                enter_k
            } else {
                follow_k * (1.04 - 0.08 * (body.inertia_weight - 0.72))
            };
            let d_ratio = if self.is_opening {
                enter_damp
            } else {
                follow_damp
            };
            let c = 2.0 * k.max(10.0).sqrt() * d_ratio;

            let lin_acc = body.follow(target, k, c, dt);

            // 5. Pendulum angular springs
            let open_atten = if self.is_opening { 0.20 } else { 1.0 };
            let motion_tilt_x =
                ((body.vel[1] * 0.000_085 + lin_acc[1] * 0.000_001_8) * tilt_strength * open_atten)
                    .clamp(-0.45, 0.45);
            let motion_tilt_y =
                ((body.vel[0] * 0.000_110 + lin_acc[0] * 0.000_002_2) * tilt_strength * open_atten)
                    .clamp(-0.45, 0.45);
            let scroll_direct_x = (-self.scroll_velocity * 0.11 * tilt_strength).clamp(-0.34, 0.34);

            let max_angle = (0.46 * tilt_strength.max(0.6)).clamp(0.32, 0.85);
            let desired_rot_x =
                (target_rot_x + motion_tilt_x + scroll_direct_x).clamp(-max_angle, max_angle);
            let desired_rot_y = (target_rot_y + motion_tilt_y).clamp(-max_angle, max_angle);
            let desired_rot_z = (idle_roll_z + body.vel[0] * 0.00004 * tilt_strength * open_atten)
                .clamp(-0.10, 0.10);

            body.tilt(
                [desired_rot_x, desired_rot_y],
                ang_k,
                ang_c,
                max_angle * 1.18,
                dt,
            );

            let roll_acc = (desired_rot_z - body.rot_z) * 140.0
                - body.rot_z_vel * (2.0 * 140.0_f64.sqrt() * 0.42);
            body.rot_z_vel += roll_acc * dt;
            body.rot_z = (body.rot_z + body.rot_z_vel * dt).clamp(-0.18, 0.18);

            // 6. Elastic jelly squash & stretch spring
            let vel_stretch = ((body.vel[1].abs() * 0.000_095 - body.vel[0].abs() * 0.000_075)
                .clamp(-0.15, 0.18))
                * jelly_strength;
            let landing_squish = (-lin_acc[1].abs() * 0.000_004).clamp(-0.06, 0.0) * jelly_strength;
            let target_squash = vel_stretch + landing_squish;

            body.squash_toward(target_squash, dt);

            // 7. Scale spring
            let sk = if self.is_opening { enter_k } else { 280.0 };
            let sc = 2.0 * sk.max(10.0).sqrt() * if self.is_opening { enter_damp } else { 0.62 };
            let s_acc = (desired_scale - body.scale) * sk - body.scale_vel * sc;
            body.scale_vel += s_acc * dt;
            body.scale = (body.scale + body.scale_vel * dt).max(0.05);

            body.hover_glow += (target_hover_glow - body.hover_glow) * (dt * 13.0).min(1.0);
        }
    }

    fn step_folder(&mut self, dt: f64, fm: &FolderViewMetrics, settings: &VitaSettings) {
        let Some(open) = &self.open_folder else {
            return;
        };
        if self.is_dismissing {
            return;
        }
        let Some(folder) = self
            .items
            .iter()
            .filter_map(crate::config::GridItem::as_folder)
            .find(|f| f.id == open.folder_id)
        else {
            return;
        };
        let drag_center = self.dragged_bubble_center(self.drag_current_pointer);
        let ang_k = 148.0_f64;
        let ang_c = 2.0 * ang_k.sqrt() * settings.wobble_damping.clamp(0.10, 0.90);
        let gyro_strength = settings.gyro_parallax_strength;
        let ambient_amp = settings.ambient_float_amount * 3.8;
        let hover_strength = settings.hover_magnetic_strength;
        let hover_wobble = settings.hover_wobble_strength;
        let ripple_push_strength = settings.neighbor_ripple_push;
        let open_p = open.progress.clamp(0.0, 1.0);
        let origin_center = self
            .bodies
            .get(&open.folder_id)
            .filter(|b| b.initialized)
            .map_or(open.origin_center, |b| Point2::new(b.pos[0], b.pos[1]));

        let drag_id = self
            .dragging_app_id
            .as_deref()
            .filter(|_| self.dragging_from_folder.as_deref() == Some(open.folder_id.as_str()));
        let folder_active_src = drag_id
            .or_else(|| {
                self.hovered_app_id
                    .as_deref()
                    .filter(|_| self.hover_enabled && !open.is_closing)
            })
            .and_then(|id| self.bodies.get(id).map(|body| (id, body.pos)));

        for (slot, app) in folder.apps.iter().take(MAX_FOLDER_ITEMS).enumerate() {
            let app_id = app.id.as_str();
            let (_, _, full_pos) = fm.slot_position(slot);
            let mini_off = FolderViewMetrics::mini_slot_screen_offset(slot);
            let mini_pos = [
                origin_center.x + mini_off.x * open.origin_radius * 0.88,
                origin_center.y + mini_off.y * open.origin_radius * 0.88,
            ];
            let gyro_shift = [
                -self.gyro_smooth[0] * 7.5 * gyro_strength * open_p,
                -self.gyro_smooth[1] * 6.0 * gyro_strength * open_p,
            ];
            let base_target = [
                mini_pos[0] + (full_pos.x - mini_pos[0]) * open_p + gyro_shift[0],
                mini_pos[1] + (full_pos.y - mini_pos[1]) * open_p + gyro_shift[1],
            ];

            let Some(body) = self.bodies.get_mut(app_id) else {
                continue;
            };
            if !body.initialized {
                body.pos = base_target;
                body.vel = [0.0, 0.0];
                body.prev_vel = [0.0, 0.0];
                body.scale = 0.24 + 0.76 * open_p;
                body.scale_vel = 0.0;
                body.enter_alpha = 1.0;
                body.initialized = true;
            }

            if drag_id == Some(app_id) {
                let lifted_scale = if self.dragging_via_touch { 1.12 } else { 1.16 };
                body.drag(drag_center, lifted_scale, settings, dt);
                continue;
            }

            let t_phase = self.elapsed_time + body.phase_offset;
            let float_x = ((t_phase * 1.18).sin() * 0.68 + (t_phase * 0.63 + 1.4).sin() * 0.32)
                * ambient_amp
                * open_p;
            let float_y = ((t_phase * 0.96 + 0.5).cos() * 0.70 + (t_phase * 1.52).sin() * 0.30)
                * ambient_amp
                * 1.15
                * open_p;
            let breath_scale =
                1.0 + (t_phase * 1.35).sin() * 0.014 * settings.ambient_float_amount * open_p;

            let mut hover_offset = [0.0, 0.0];
            let mut target_scale = (0.24 + 0.76 * open_p) * breath_scale;
            let mut target_rot_x =
                (t_phase * 0.92 + 0.4).sin() * 0.032 * settings.ambient_float_amount * open_p
                    - self.gyro_smooth[1] * 0.08 * gyro_strength * open_p;
            let mut target_rot_y =
                (t_phase * 0.78 + 1.1).cos() * 0.032 * settings.ambient_float_amount * open_p
                    + self.gyro_smooth[0] * 0.10 * gyro_strength * open_p;
            let mut target_hover_glow = 0.0;

            if !open.is_closing && open_p > 0.55 && self.launch_state.is_none() {
                if self.pressed_app_id.as_deref() == Some(app_id) {
                    target_scale *= if self.hover_enabled { 1.09 } else { 0.94 };
                    target_hover_glow = 0.95;
                } else if self.hover_enabled
                    && self.context_menu.is_none()
                    && let Some(ptr) = self.pointer_location
                {
                    let dx = ptr.x - base_target[0];
                    let dy = ptr.y - base_target[1];
                    let dist = dx.hypot(dy);
                    let influence_r = fm.bubble_radius * 2.25;
                    if dist < influence_r && dist > 0.001 {
                        let w = (1.0 - dist / influence_r).powf(1.85) * hover_strength;
                        hover_offset = [dx * 0.065 * w, dy * 0.065 * w];
                        if self.hovered_app_id.as_deref() == Some(app_id)
                            || dist < fm.bubble_radius * 1.12
                        {
                            target_scale *= 1.0 + 0.08 * hover_strength;
                            target_hover_glow = 1.0;
                            let inv_r = 1.0 / fm.bubble_radius.max(1.0);
                            target_rot_y += (dx * inv_r).clamp(-1.0, 1.0) * 0.28 * hover_wobble;
                            target_rot_x += -(dy * inv_r).clamp(-1.0, 1.0) * 0.28 * hover_wobble;
                        } else {
                            target_hover_glow = w * 0.22;
                        }
                    }
                }
            }

            let mut neighbor_push = [0.0, 0.0];
            if !open.is_closing
                && open_p > 0.55
                && let Some((src_id, src_pos)) = folder_active_src
                && src_id != app_id
                && ripple_push_strength > 0.01
            {
                let away = [base_target[0] - src_pos[0], base_target[1] - src_pos[1]];
                let dist = away[0].hypot(away[1]);
                let push_radius = fm.col_pitch * 1.55;
                if dist > 1.0 && dist < push_radius {
                    let falloff = (1.0 - dist / push_radius).powi(2);
                    let mag = 14.0 * falloff * ripple_push_strength;
                    neighbor_push = [(away[0] / dist) * mag, (away[1] / dist) * mag];
                }
            }

            let target = [
                base_target[0] + float_x + hover_offset[0] + neighbor_push[0],
                base_target[1] + float_y + hover_offset[1] + neighbor_push[1],
            ];
            let k: f64 = if open.is_closing { 360.0 } else { 260.0 };
            let c = 2.0 * k.sqrt() * 0.78;
            body.follow(target, k, c, dt);
            body.tilt([target_rot_x, target_rot_y], ang_k, ang_c, 0.65, dt);
            body.rot_z *= (1.0 - dt * 10.0).max(0.0);
            body.squash_toward(0.0, dt);

            let sk = 290.0_f64;
            let sc = 2.0 * sk.sqrt() * 0.72;
            let s_acc = (target_scale - body.scale) * sk - body.scale_vel * sc;
            body.scale_vel += s_acc * dt;
            body.scale = (body.scale + body.scale_vel * dt).max(0.05);
            body.hover_glow += (target_hover_glow - body.hover_glow) * (dt * 13.0).min(1.0);
        }
    }

    fn step_search(&mut self, dt: f64, metrics: &VitaGridMetrics, settings: &VitaSettings) {
        if self.is_dismissing || self.launch_state.is_some() {
            return;
        }
        if !self.search.active {
            // While search fades out, gently tuck exiting folder-member apps back toward their parent orb.
            if self.search.progress > 0.002 {
                let k = 280.0_f64;
                let c = 2.0 * k.sqrt() * 0.82;
                for i in 0..self.search.matches.len() {
                    let Some(fid) = self.search.matches[i].folder_id.as_deref() else {
                        continue;
                    };
                    let origin = self
                        .bodies
                        .get(fid)
                        .filter(|b| b.initialized)
                        .map(|b| b.pos);
                    let app_id = self.search.matches[i].app.id.as_str();
                    if let (Some(target), Some(body)) = (origin, self.bodies.get_mut(app_id)) {
                        body.follow(target, k, c, dt);
                        body.scale += (0.35 - body.scale) * (dt * 10.0).min(1.0);
                    }
                }
            }
            return;
        }
        let sm = SearchViewMetrics::new(metrics.viewport_size, metrics);
        let vis_len = self.search.visible_matches().len();
        if vis_len == 0 {
            return;
        }
        let ang_k = 148.0_f64;
        let ang_c = 2.0 * ang_k.sqrt() * settings.wobble_damping.clamp(0.10, 0.90);
        let gyro_strength = settings.gyro_parallax_strength;
        let ambient_amp = settings.ambient_float_amount * 3.8;
        let hover_strength = settings.hover_magnetic_strength;
        let hover_wobble = settings.hover_wobble_strength;
        let ripple_push_strength = settings.neighbor_ripple_push;
        let tilt_strength = settings.tilt_angle_strength;
        let jelly_strength = settings.jelly_squash_strength;
        let active_src = self
            .hovered_app_id
            .as_deref()
            .filter(|_| self.hover_enabled)
            .and_then(|id| self.bodies.get(id).map(|b| (id, b.pos)));

        for slot in 0..vis_len {
            let app_id = self.search.matches[slot].app.id.as_str();
            let (_, _, slot_pos) = sm.slot_position(slot, vis_len, metrics);
            let base_target = [
                slot_pos.x - self.gyro_smooth[0] * 10.0 * gyro_strength,
                slot_pos.y - self.gyro_smooth[1] * 7.5 * gyro_strength,
            ];
            let Some(body) = self.bodies.get_mut(app_id) else {
                continue;
            };
            if !body.initialized {
                body.pos = base_target;
                body.vel = [0.0, 0.0];
                body.prev_vel = [0.0, 0.0];
                body.scale = 1.0;
                body.scale_vel = 0.0;
                body.enter_alpha = 1.0;
                body.initialized = true;
            }

            let t_phase = self.elapsed_time + body.phase_offset;
            let float_x =
                ((t_phase * 1.18).sin() * 0.68 + (t_phase * 0.63 + 1.4).sin() * 0.32) * ambient_amp;
            let float_y = ((t_phase * 0.96 + 0.5).cos() * 0.70 + (t_phase * 1.52).sin() * 0.30)
                * ambient_amp
                * 1.18;
            let breath_scale = 1.0 + (t_phase * 1.35).sin() * 0.015 * settings.ambient_float_amount;
            let mut hover_offset = [0.0, 0.0];
            let mut target_scale = breath_scale;
            let mut target_rot_x =
                (t_phase * 0.92 + 0.4).sin() * 0.036 * settings.ambient_float_amount
                    - self.gyro_smooth[1] * 0.08 * gyro_strength;
            let mut target_rot_y =
                (t_phase * 0.78 + 1.1).cos() * 0.036 * settings.ambient_float_amount
                    + self.gyro_smooth[0] * 0.10 * gyro_strength;
            let mut target_hover_glow = 0.0;

            if self.pressed_app_id.as_deref() == Some(app_id) {
                target_scale = if self.hover_enabled { 1.10 } else { 0.94 };
                target_hover_glow = 0.95;
            } else if self.hover_enabled
                && let Some(ptr) = self.pointer_location
            {
                let (dx, dy) = (ptr.x - base_target[0], ptr.y - base_target[1]);
                let dist = dx.hypot(dy);
                let influence_r = metrics.bubble_radius * 2.45;
                if dist < influence_r && dist > 0.001 {
                    let w = (1.0 - dist / influence_r).powf(1.85) * hover_strength;
                    hover_offset = [dx * 0.075 * w, dy * 0.075 * w];
                    let inv_r = 1.0 / metrics.bubble_radius.max(1.0);
                    if self.hovered_app_id.as_deref() == Some(app_id)
                        || dist < metrics.bubble_radius * 1.14
                    {
                        target_scale = breath_scale * (1.0 + 0.085 * hover_strength);
                        target_hover_glow = 1.0;
                        target_rot_y += (dx * inv_r).clamp(-1.0, 1.0) * 0.28 * hover_wobble;
                        target_rot_x -= (dy * inv_r).clamp(-1.0, 1.0) * 0.28 * hover_wobble;
                    } else {
                        target_hover_glow = w * 0.24;
                    }
                }
            }

            let mut neighbor_push = [0.0, 0.0];
            if let Some((src_id, src_pos)) = active_src
                && src_id != app_id
                && ripple_push_strength > 0.01
            {
                let away = [base_target[0] - src_pos[0], base_target[1] - src_pos[1]];
                let dist = away[0].hypot(away[1]);
                let push_r = metrics.col_pitch * 1.45;
                if dist > 1.0 && dist < push_r {
                    let falloff = (1.0 - dist / push_r).powi(2);
                    let mag = 10.0 * falloff * ripple_push_strength;
                    neighbor_push = [(away[0] / dist) * mag, (away[1] / dist) * mag];
                }
            }

            let target = [
                base_target[0] + float_x + hover_offset[0] + neighbor_push[0],
                base_target[1] + float_y + hover_offset[1] + neighbor_push[1],
            ];
            let k = settings.bubble_follow_stiffness.max(210.0);
            let c = 2.0 * k.sqrt() * settings.bubble_follow_damping.max(0.72);
            let lin_acc = body.follow(target, k, c, dt);
            let motion_x = ((body.vel[1] * 0.000_085 + lin_acc[1] * 0.000_001_8) * tilt_strength)
                .clamp(-0.42, 0.42);
            let motion_y = ((body.vel[0] * 0.000_110 + lin_acc[0] * 0.000_002_2) * tilt_strength)
                .clamp(-0.42, 0.42);
            body.tilt(
                [target_rot_x + motion_x, target_rot_y + motion_y],
                ang_k,
                ang_c,
                0.65,
                dt,
            );
            body.rot_z *= (1.0 - dt * 10.0).max(0.0);
            let stretch = ((body.vel[1].abs() * 0.000_095 - body.vel[0].abs() * 0.000_075)
                .clamp(-0.14, 0.16))
                * jelly_strength;
            body.squash_toward(stretch, dt);
            let sk = 290.0_f64;
            let s_acc =
                (target_scale - body.scale) * sk - body.scale_vel * (2.0 * sk.sqrt() * 0.68);
            body.scale_vel += s_acc * dt;
            body.scale = (body.scale + body.scale_vel * dt).max(0.05);
            body.enter_alpha = 1.0;
            body.hover_glow += (target_hover_glow - body.hover_glow) * (dt * 13.0).min(1.0);
        }
    }

    fn enter_post_spin_phase(
        &mut self,
        launch: &mut LaunchAnimationState,
        speed: f64,
        settings: &VitaSettings,
    ) {
        if settings.wind_up_before_fly_out > 0.01 {
            launch.phase = LaunchAnimationPhase::WindUp {
                elapsed: 0.0,
                duration: 0.25 / speed,
            };
        } else {
            self.begin_fly_out(launch, speed);
        }
    }

    fn begin_fly_out(&mut self, launch: &mut LaunchAnimationState, speed: f64) {
        launch.phase = LaunchAnimationPhase::FlyOut {
            elapsed: 0.0,
            duration: 0.40 / speed,
        };
        self.events.push(EngineEvent::FocusLaunchedApp);
        if !launch.played_fly_out_sound {
            launch.played_fly_out_sound = true;
            self.events.push(EngineEvent::Sound(SoundCue::FlyOutWhoosh));
        }
    }
}
