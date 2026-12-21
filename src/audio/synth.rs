use std::f64::consts::PI;
use std::sync::Arc;

use crate::engine::physics::SoundCue;

pub const SYNTH_SAMPLE_RATE: u32 = 48_000;
pub const SYNTH_CHANNELS: u16 = 2;

/// Pre-synthesizes all PS Vita-inspired procedural crystalline water-drop & glass-chime cues
/// into stereo interleaved 48 kHz `f32` PCM buffers (zero external asset dependency).
#[must_use]
pub fn synthesize_cue(cue: SoundCue) -> Arc<[f32]> {
    let samples = match cue {
        SoundCue::HoverTick => synthesize_droplet(0.075, 1180.0, 1620.0, 2.0, 0.18, 0.003, 36.0),
        SoundCue::BubblePick => synthesize_droplet(0.110, 520.0, 960.0, 2.45, 0.22, 0.004, 24.0),
        SoundCue::BubbleDrop => synthesize_droplet(0.125, 860.0, 480.0, 1.98, 0.20, 0.003, 22.0),
        SoundCue::PageTurn => synthesize_silk_swipe(0.20),
        SoundCue::BubbleLaunch => {
            synthesize_crystal_chord(0.44, &[659.25, 987.77, 1318.5, 1975.5], 1.18, 7.5)
        }
        SoundCue::FlyOutWhoosh => synthesize_airy_burst(0.34),
        SoundCue::OpenBoard => {
            synthesize_crystal_chord(0.42, &[523.25, 659.25, 783.99, 1046.5], 1.03, 6.8)
        }
        SoundCue::DismissBoard => synthesize_droplet(0.16, 740.0, 390.0, 1.5, 0.16, 0.005, 18.0),
        SoundCue::CancelWait => synthesize_droplet(0.14, 620.0, 340.0, 1.6, 0.15, 0.004, 20.0),
        SoundCue::FolderOpen => {
            synthesize_crystal_chord(0.28, &[587.33, 880.0, 1174.66], 1.06, 9.0)
        }
        SoundCue::FolderClose => synthesize_droplet(0.15, 760.0, 440.0, 1.8, 0.17, 0.004, 22.0),
        SoundCue::FolderCreate => {
            synthesize_crystal_chord(0.32, &[523.25, 783.99, 1046.5, 1567.98], 1.12, 8.2)
        }
        SoundCue::EditModeToggle => {
            synthesize_droplet(0.095, 920.0, 1280.0, 2.2, 0.18, 0.003, 28.0)
        }
    };
    Arc::from(samples)
}

#[must_use]
pub const fn default_cue_gain(cue: SoundCue) -> f32 {
    match cue {
        SoundCue::HoverTick => 0.24,
        SoundCue::PageTurn | SoundCue::FolderClose => 0.46,
        SoundCue::BubblePick => 0.48,
        SoundCue::BubbleDrop => 0.54,
        SoundCue::BubbleLaunch => 0.72,
        SoundCue::FlyOutWhoosh => 0.52,
        SoundCue::OpenBoard => 0.58,
        SoundCue::DismissBoard => 0.42,
        SoundCue::CancelWait | SoundCue::EditModeToggle => 0.44,
        SoundCue::FolderOpen => 0.56,
        SoundCue::FolderCreate => 0.62,
    }
}

fn frame_count(duration: f64) -> usize {
    ((f64::from(SYNTH_SAMPLE_RATE) * duration) as usize).max(64)
}

fn synthesize_droplet(
    duration: f64,
    start_freq: f64,
    end_freq: f64,
    overtone_ratio: f64,
    overtone_gain: f64,
    attack: f64,
    decay: f64,
) -> Vec<f32> {
    let sr = f64::from(SYNTH_SAMPLE_RATE);
    let count = frame_count(duration);
    let mut out = Vec::with_capacity(count * 2);
    let mut phase1 = 0.0_f64;
    let mut phase2 = 0.0_f64;

    for i in 0..count {
        let t = i as f64 / sr;
        let frac = (t / duration).min(1.0);
        let freq = start_freq + (end_freq - start_freq) * (1.0 - (1.0 - frac).powf(2.2));
        phase1 += (2.0 * PI * freq) / sr;
        phase2 += (2.0 * PI * freq * overtone_ratio) / sr;

        let env_in = (t / attack.max(0.001)).min(1.0);
        let env_out = (-t * decay).exp();
        let tail = 1.0 - frac.powi(6);
        let sample = (phase1.sin() + phase2.sin() * overtone_gain) * env_in * env_out * tail * 0.42;

        out.push(sample as f32);
        out.push((sample * 0.98) as f32);
    }
    out
}

fn synthesize_silk_swipe(duration: f64) -> Vec<f32> {
    let sr = f64::from(SYNTH_SAMPLE_RATE);
    let count = frame_count(duration);
    let mut out = Vec::with_capacity(count * 2);
    let mut phase_a = 0.0_f64;
    let mut phase_b = 0.0_f64;
    let mut noise_lp = 0.0_f64;
    let mut seed: u32 = 0x1357_9BDF;

    for i in 0..count {
        let t = i as f64 / sr;
        let frac = t / duration;
        let bell = (PI * frac).sin();

        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let white = (f64::from(seed >> 16) / 32_768.0) - 1.0;
        noise_lp += (white - noise_lp) * 0.09;

        let fa = 440.0 + 360.0 * frac;
        let fb = 660.0 + 520.0 * frac;
        phase_a += (2.0 * PI * fa) / sr;
        phase_b += (2.0 * PI * fb) / sr;

        let tone = (phase_a.sin() * 0.55 + phase_b.sin() * 0.30) * (-t * 14.0).exp() * 0.25;
        let silk = noise_lp * bell * bell * 0.16;
        let val = tone + silk;

        out.push((val * (1.0 - 0.18 * frac)) as f32);
        out.push((val * (0.82 + 0.18 * frac)) as f32);
    }
    out
}

fn synthesize_crystal_chord(duration: f64, freqs: &[f64], glide_up: f64, decay: f64) -> Vec<f32> {
    let sr = f64::from(SYNTH_SAMPLE_RATE);
    let count = frame_count(duration);
    let mut out = Vec::with_capacity(count * 2);
    let mut phases = vec![0.0_f64; freqs.len()];

    for i in 0..count {
        let t = i as f64 / sr;
        let mut sum_l = 0.0_f64;
        let mut sum_r = 0.0_f64;

        for (idx, &base_f) in freqs.iter().enumerate() {
            let onset = idx as f64 * 0.022;
            if t < onset {
                continue;
            }
            let local_t = t - onset;
            let glide = 1.0 + (glide_up - 1.0) * (1.0 - (-local_t * 18.0).exp());
            let f = base_f * glide;
            phases[idx] += (2.0 * PI * f) / sr;

            let env = (local_t / 0.008).min(1.0) * (-local_t * (decay + idx as f64 * 1.1)).exp();
            let s = (phases[idx].sin() + 0.20 * (phases[idx] * 2.0).sin())
                * env
                * (0.20 / (1 + idx / 2) as f64);
            let pan = 0.5 + (idx as f64 - (freqs.len() - 1) as f64 * 0.5) * 0.12;
            sum_l += s * (1.0 - pan * 0.35);
            sum_r += s * (0.65 + pan * 0.35);
        }

        let fade_tail = 1.0 - (t / duration).min(1.0).powi(8);
        out.push((sum_l * fade_tail) as f32);
        out.push((sum_r * fade_tail) as f32);
    }
    out
}

fn synthesize_airy_burst(duration: f64) -> Vec<f32> {
    let sr = f64::from(SYNTH_SAMPLE_RATE);
    let count = frame_count(duration);
    let mut out = Vec::with_capacity(count * 2);
    let mut lp = 0.0_f64;
    let mut phase = 0.0_f64;
    let mut seed: u32 = 0x9E37_79B9;

    for i in 0..count {
        let t = i as f64 / sr;
        let frac = (t / duration).min(1.0);
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let white = (f64::from(seed >> 16) / 32_768.0) - 1.0;
        let cutoff = 0.04 + 0.24 * (PI * frac).sin();
        lp += (white - lp) * cutoff;

        let f = 220.0 + 680.0 * frac.powf(1.5);
        phase += (2.0 * PI * f) / sr;
        let env = (PI * frac).sin().powf(1.4);
        let sample = (lp * 0.28 + phase.sin() * 0.12 * (1.0 - frac)) * env;
        out.push(sample as f32);
        out.push(sample as f32);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_procedural_cues_produce_finite_stereo_pcm() {
        let cues = [
            SoundCue::OpenBoard,
            SoundCue::DismissBoard,
            SoundCue::HoverTick,
            SoundCue::PageTurn,
            SoundCue::BubblePick,
            SoundCue::BubbleDrop,
            SoundCue::BubbleLaunch,
            SoundCue::FlyOutWhoosh,
            SoundCue::CancelWait,
            SoundCue::FolderOpen,
            SoundCue::FolderClose,
            SoundCue::FolderCreate,
            SoundCue::EditModeToggle,
        ];
        for cue in cues {
            let pcm = synthesize_cue(cue);
            assert!(pcm.len() >= 128);
            assert_eq!(pcm.len() % 2, 0);
            assert!(pcm.iter().all(|s| s.is_finite() && s.abs() <= 1.2));
        }
    }
}
