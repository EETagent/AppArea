use std::f64::consts::PI;

use crate::config::settings::VitaSettings;
use crate::engine::layout::{Point2, VitaGridMetrics};
use crate::engine::physics::BubbleRenderState;

pub const ECHO_SHELL_COUNT: usize = 15;

#[derive(Debug, Clone, PartialEq)]
pub enum LaunchAnimationPhase {
    Idle,
    Spinning {
        elapsed: f64,
        duration: f64,
    },
    WaitingSpin {
        elapsed: f64,
        angle: f64,
        angular_velocity: f64,
        next_pulse_at: f64,
    },
    SettlingSpin {
        elapsed: f64,
        duration: f64,
        start_angle: f64,
        target_angle: f64,
    },
    WindUp {
        elapsed: f64,
        duration: f64,
    },
    FlyOut {
        elapsed: f64,
        duration: f64,
    },
    FadingOutBackground {
        elapsed: f64,
        duration: f64,
    },
    Finished,
}

#[derive(Debug, Clone)]
pub struct LaunchAnimationState {
    pub app_index: usize,
    pub app_id: String,
    pub start_center: Point2,
    pub phase: LaunchAnimationPhase,
    pub is_target_app_ready: bool,
    pub uses_readiness_sync: bool,
    pub spin_angle: f64,
    pub spin_angular_vel: f64,
    pub bg_fade_elapsed: f64,
    pub bg_fade_started: bool,
    pub played_fly_out_sound: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct EchoShellSpec {
    pub scale: f32,
    pub alpha: f32,
}

#[inline]
#[must_use]
pub fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 5th-order C2 continuous smootherstep (zero velocity and zero acceleration jerk at endpoints).
#[inline]
#[must_use]
pub fn smootherstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Solves a C1-continuous quadratic deceleration from `(current_angle, angular_vel)`
/// landing smoothly at an exact `0°` (`2π * k`) front-facing revolution.
#[must_use]
pub fn solve_c1_settle_target(
    current_angle: f64,
    angular_vel: f64,
    min_total_angle: f64,
) -> (f64, f64) {
    let two_pi = PI * 2.0;
    let floor_angle = min_total_angle.max(current_angle + two_pi * 0.36);
    let target_angle = (floor_angle / two_pi).ceil() * two_pi;
    let delta_angle = (target_angle - current_angle).max(two_pi * 0.25);
    // For quadratic ease-out p(t) = 1 - (1 - t/D)^2, initial velocity v(0) = 2 * delta / D.
    let duration = ((2.0 * delta_angle) / angular_vel.max(3.5)).clamp(0.22, 0.44);
    (target_angle, duration)
}

/// Computes all 15 concentric radial zoom-blur echo shells for the fly-out burst pass.
#[must_use]
pub fn compute_echo_shells(base_scale: f32, base_alpha: f32, zoom_blur: f32) -> [EchoShellSpec; ECHO_SHELL_COUNT] {
    let spread = 0.21 * zoom_blur;
    let mut weights = [0.0_f32; ECHO_SHELL_COUNT];
    let mut total_weight = 0.0_f32;

    for (e, w_slot) in weights.iter_mut().enumerate() {
        let frac = e as f32 / (ECHO_SHELL_COUNT - 1) as f32;
        let dist = (frac - 0.58).abs();
        let w = (-dist * dist * 4.8).exp();
        *w_slot = w;
        total_weight += w;
    }

    let inv_total = 1.0 / total_weight.max(0.001);
    let mut shells = [EchoShellSpec {
        scale: base_scale,
        alpha: 0.0,
    }; ECHO_SHELL_COUNT];

    for e in 0..ECHO_SHELL_COUNT {
        let frac = e as f32 / (ECHO_SHELL_COUNT - 1) as f32;
        let scale_mul = 1.0 + (frac - 0.58) * spread * 1.95;
        let shell_alpha = (base_alpha * weights[e] * inv_total * 1.55).clamp(0.0, 1.0);
        shells[e] = EchoShellSpec {
            scale: base_scale * scale_mul,
            alpha: shell_alpha,
        };
    }

    shells
}

/// Evaluates the launching orb's 3D transform and optical state for the active launch phase.
#[must_use]
pub fn build_launching_bubble_state(
    app_id: &str,
    global_index: usize,
    page: usize,
    launch: &LaunchAnimationState,
    screen_center: Point2,
    metrics: &VitaGridMetrics,
    settings: &VitaSettings,
) -> Option<BubbleRenderState> {
    let pop_scale = settings.pop_height_and_scale;
    let spins = f64::from(settings.open_spins.max(1));
    let wind_up = settings.wind_up_before_fly_out;
    let wind_up_min_scale = (pop_scale * (1.0 - 0.68 * wind_up).max(0.26)).max(0.36);

    match launch.phase {
        LaunchAnimationPhase::Idle
        | LaunchAnimationPhase::FadingOutBackground { .. }
        | LaunchAnimationPhase::Finished => None,

        LaunchAnimationPhase::Spinning { elapsed, duration } => {
            let p = (elapsed / duration.max(0.001)).clamp(0.0, 1.0);
            let pos_ease = 1.0 - (1.0 - p).powf(2.8);
            let arc_lift = -metrics.viewport_size.height
                * 0.11
                * (pop_scale - 1.0).max(0.25)
                * (PI * p).sin();
            let cx = launch.start_center.x + (screen_center.x - launch.start_center.x) * pos_ease;
            let cy = launch.start_center.y
                + (screen_center.y - launch.start_center.y) * pos_ease
                + arc_lift;

            let pop_impulse = (PI * (p * 2.4).min(1.0)).sin() * 0.07 * settings.jelly_squash_strength;
            let sy = (1.0 + pop_impulse).sqrt() as f32;
            let sx = 1.0 / sy;

            let apex_boost = (PI * p).sin() * (pop_scale - 1.0) * 0.55;
            let scale_ease = 1.0 - (1.0 - p).powf(2.3);
            let scale = 1.0 + (pop_scale - 1.0) * scale_ease * 0.72 + apex_boost;

            let spin_ease = 1.0 - (1.0 - p).powf(2.15);
            let fallback_rot_y = spins * PI * 2.0 * spin_ease;
            let rot_y = if launch.spin_angle > 0.0001 {
                launch.spin_angle
            } else {
                fallback_rot_y
            };
            // Diagonal 3D coin flip (~18 deg peak tilt on X/Z)
            let rot_x = -0.26 * (PI * p).sin();
            let rot_z = 0.12 * (PI * p).sin();

            Some(BubbleRenderState {
                app_id: app_id.to_owned(),
                global_index,
                page,
                screen_center: Point2::new(cx, cy),
                radius: metrics.bubble_radius,
                scale: scale as f32,
                squash_x: sx,
                squash_y: sy,
                hover_glow: (0.45 * (1.0 - p)) as f32,
                alpha: 1.0,
                label_alpha: 0.0,
                rot_x: rot_x as f32,
                rot_y: rot_y as f32,
                rot_z: rot_z as f32,
                shadow_boost: (1.0 + 0.85 * scale_ease) as f32,
                zoom_blur_amount: 0.0,
                is_dragging: false,
                is_launching: true,
                is_focused: false,
            })
        }

        LaunchAnimationPhase::WaitingSpin { elapsed, angle, .. } => {
            let base_center_scale = 1.0 + (pop_scale - 1.0) * 0.72;
            let pulse = (elapsed * 4.2).sin();
            let scale = base_center_scale + pulse * 0.038;
            let hover_glow = (0.24 + 0.16 * (0.5 + 0.5 * pulse)) as f32;
            let rot_x = -0.075 * (elapsed * 3.1).sin();

            Some(BubbleRenderState {
                app_id: app_id.to_owned(),
                global_index,
                page,
                screen_center,
                radius: metrics.bubble_radius,
                scale: scale as f32,
                squash_x: 1.0,
                squash_y: 1.0,
                hover_glow,
                alpha: 1.0,
                label_alpha: 0.0,
                rot_x: rot_x as f32,
                rot_y: angle as f32,
                rot_z: 0.0,
                shadow_boost: (1.55 + 0.12 * pulse) as f32,
                zoom_blur_amount: 0.0,
                is_dragging: false,
                is_launching: true,
                is_focused: false,
            })
        }

        LaunchAnimationPhase::SettlingSpin {
            elapsed,
            duration,
            start_angle,
            target_angle,
        } => {
            let p = (elapsed / duration.max(0.001)).clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - p) * (1.0 - p);
            let rot_y = start_angle + (target_angle - start_angle) * ease;
            let base_center_scale = 1.0 + (pop_scale - 1.0) * 0.72;
            let hover_glow = (0.28 * (1.0 - p)) as f32;

            Some(BubbleRenderState {
                app_id: app_id.to_owned(),
                global_index,
                page,
                screen_center,
                radius: metrics.bubble_radius,
                scale: base_center_scale as f32,
                squash_x: 1.0,
                squash_y: 1.0,
                hover_glow,
                alpha: 1.0,
                label_alpha: 0.0,
                rot_x: 0.0,
                rot_y: rot_y as f32,
                rot_z: 0.0,
                shadow_boost: 1.55,
                zoom_blur_amount: 0.0,
                is_dragging: false,
                is_launching: true,
                is_focused: false,
            })
        }

        LaunchAnimationPhase::WindUp { elapsed, duration } => {
            let p = (elapsed / duration.max(0.001)).clamp(0.0, 1.0);
            let ease = smoothstep(0.0, 1.0, p);
            let start_wind_scale = 1.0 + (pop_scale - 1.0) * 0.72;
            let scale = start_wind_scale + (wind_up_min_scale - start_wind_scale) * ease;
            let sq = -0.06 * (PI * p).sin() * settings.jelly_squash_strength;
            let sy = (1.0 + sq).max(0.8).sqrt() as f32;
            let sx = 1.0 / sy;

            Some(BubbleRenderState {
                app_id: app_id.to_owned(),
                global_index,
                page,
                screen_center,
                radius: metrics.bubble_radius,
                scale: scale as f32,
                squash_x: sx,
                squash_y: sy,
                hover_glow: (0.35 * ease) as f32,
                alpha: 1.0,
                label_alpha: 0.0,
                rot_x: 0.0,
                rot_y: 0.0,
                rot_z: 0.0,
                shadow_boost: (1.4 - 0.7 * ease) as f32,
                zoom_blur_amount: 0.0,
                is_dragging: false,
                is_launching: true,
                is_focused: false,
            })
        }

        LaunchAnimationPhase::FlyOut { elapsed, duration } => {
            let p = (elapsed / duration.max(0.001)).clamp(0.0, 1.0);
            let base_scale = if wind_up > 0.01 {
                wind_up_min_scale
            } else {
                pop_scale
            };
            let zoom_curve = p.powf(2.55);
            let scale = base_scale + (settings.fly_out_zoom - base_scale) * zoom_curve;

            let fade_start = settings.fly_out_fade_start.clamp(0.05, 0.95);
            let alpha = if p <= fade_start {
                1.0
            } else {
                let ft = (p - fade_start) / (1.0 - fade_start).max(0.001);
                1.0 - smootherstep(0.0, 1.0, ft)
            };

            let blur_intensity =
                (PI * (p * 1.12).min(1.0)).sin() * p.powf(0.58) * settings.motion_blur_intensity;

            Some(BubbleRenderState {
                app_id: app_id.to_owned(),
                global_index,
                page,
                screen_center,
                radius: metrics.bubble_radius,
                scale: scale as f32,
                squash_x: 1.0,
                squash_y: 1.0,
                hover_glow: (0.30 * (1.0 - p)) as f32,
                alpha: alpha as f32,
                label_alpha: 0.0,
                rot_x: 0.0,
                rot_y: 0.0,
                rot_z: 0.0,
                shadow_boost: (1.0 - p * 2.8).max(0.0) as f32,
                zoom_blur_amount: blur_intensity as f32,
                is_dragging: false,
                is_launching: true,
                is_focused: false,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c1_settle_lands_on_exact_front_face_multiple_of_two_pi() {
        let two_pi = PI * 2.0;
        let (target, dur) = solve_c1_settle_target(two_pi * 1.4, 12.0, two_pi * 2.0);
        let turns = target / two_pi;
        assert!((turns - turns.round()).abs() < 1e-9);
        assert!(target >= two_pi * 2.0);
        assert!((0.22..=0.44).contains(&dur));
    }

    #[test]
    fn echo_shells_produce_15_ordered_shells() {
        let shells = compute_echo_shells(4.0, 0.9, 1.0);
        assert_eq!(shells.len(), 15);
        for w in shells.windows(2) {
            assert!(w[1].scale > w[0].scale);
        }
    }
}
