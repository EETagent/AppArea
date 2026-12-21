pub mod pack;
pub mod synth;

use std::collections::HashMap;
use std::path::PathBuf;
#[cfg(feature = "audio")]
use std::sync::Arc;
#[cfg(feature = "audio")]
use std::time::{Duration, Instant};

#[cfg(feature = "audio")]
use crossbeam_channel::RecvTimeoutError;
use crossbeam_channel::{Receiver, Sender, bounded};

use crate::audio::pack::PredecodedPcm;
#[cfg(feature = "audio")]
use crate::audio::pack::{LoadedAudioPack, cue_base_name, load_audio_pack};
#[cfg(feature = "audio")]
use crate::audio::synth::default_cue_gain;
use crate::audio::synth::{SYNTH_CHANNELS, SYNTH_SAMPLE_RATE, synthesize_cue};
use crate::config::settings::{AudioSourceMode, VitaSettings};
use crate::engine::physics::SoundCue;

#[cfg(feature = "audio")]
const IDLE_STREAM_SUSPEND_DELAY: Duration = Duration::from_millis(2100);
#[cfg(feature = "audio")]
const HOVER_MIN_INTERVAL: Duration = Duration::from_millis(55);
#[cfg(feature = "audio")]
const BGM_FADE_IN_MS: usize = 500;
#[cfg(feature = "audio")]
const BGM_FADE_OUT_MS: usize = 350;
#[cfg(feature = "audio")]
const BGM_ENV_ACTIVE: u8 = 0;
#[cfg(feature = "audio")]
const BGM_ENV_FADE_OUT_STOP: u8 = 1;

#[derive(Debug, Clone)]
pub struct AudioConfig {
    pub master_enabled: bool,
    pub bgm_enabled: bool,
    pub bgm_volume: f32,
    pub sfx_enabled: bool,
    pub sfx_volume: f32,
    pub source_mode: AudioSourceMode,
}

impl From<&VitaSettings> for AudioConfig {
    fn from(s: &VitaSettings) -> Self {
        Self {
            master_enabled: s.audio_master_enabled,
            bgm_enabled: s.bgm_enabled,
            bgm_volume: s.bgm_volume as f32,
            sfx_enabled: s.sound_effects_enabled,
            sfx_volume: s.sound_effects_volume as f32,
            source_mode: s.audio_source,
        }
    }
}

#[allow(dead_code)]
enum AudioCommand {
    PlayCue(SoundCue),
    BoardShown,
    BoardFadingOut,
    BoardFadeRestored,
    BoardHidden,
    UpdateConfig(AudioConfig),
    ReloadPack,
    Shutdown,
}

/// Non-blocking off-main-thread audio controller with drop-in PS Vita audio pack support,
/// procedural water-drop synth fallback, pre-decoded `< 5ms` SFX PCM buffers, and automatic
/// OS audio stream suspension ~2 seconds after hide for 0.0% idle power draw.
pub struct AudioEngine {
    tx: Sender<AudioCommand>,
}

impl AudioEngine {
    #[must_use]
    pub fn spawn(search_dirs: Vec<PathBuf>, initial_config: AudioConfig) -> Self {
        let (tx, rx) = bounded(128);
        let _ = std::thread::Builder::new()
            .name("apparea-audio".to_owned())
            .spawn(move || audio_worker_loop(&rx, &search_dirs, initial_config));
        Self { tx }
    }

    pub fn play_cue(&self, cue: SoundCue) {
        let _ = self.tx.try_send(AudioCommand::PlayCue(cue));
    }

    pub fn on_board_shown(&self) {
        let _ = self.tx.try_send(AudioCommand::BoardShown);
    }

    pub fn on_board_fading_out(&self) {
        let _ = self.tx.try_send(AudioCommand::BoardFadingOut);
    }

    pub fn on_board_fade_restored(&self) {
        let _ = self.tx.try_send(AudioCommand::BoardFadeRestored);
    }

    pub fn on_board_hidden(&self) {
        let _ = self.tx.try_send(AudioCommand::BoardHidden);
    }

    pub fn update_config(&self, config: AudioConfig) {
        let _ = self.tx.try_send(AudioCommand::UpdateConfig(config));
    }

    pub fn reload_pack(&self) {
        let _ = self.tx.try_send(AudioCommand::ReloadPack);
    }

    pub fn shutdown(&self) {
        let _ = self.tx.try_send(AudioCommand::Shutdown);
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn prebuild_synth_bank() -> HashMap<SoundCue, PredecodedPcm> {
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
    cues.into_iter()
        .map(|cue| {
            (
                cue,
                PredecodedPcm {
                    samples: synthesize_cue(cue),
                    sample_rate: SYNTH_SAMPLE_RATE,
                    channels: SYNTH_CHANNELS,
                },
            )
        })
        .collect()
}

#[cfg(feature = "audio")]
fn bgm_is_audible(cfg: &AudioConfig) -> bool {
    cfg.master_enabled
        && cfg.bgm_enabled
        && cfg.bgm_volume > 0.005
        && !matches!(cfg.source_mode, AudioSourceMode::Muted)
}

#[cfg(feature = "audio")]
fn effective_bgm_volume(cfg: &AudioConfig, pack: &LoadedAudioPack) -> f32 {
    (cfg.bgm_volume * pack.metadata.bgm_gain).clamp(0.0, 1.0)
}

/// Frame-aligned raised-cosine S-curve BGM fade envelope supporting smooth fade-in,
/// fade-out to clean stream termination, and click-free mid-fade reversal.
#[cfg(feature = "audio")]
struct BgmEnvelope {
    mode: Arc<std::sync::atomic::AtomicU8>,
    progress: f32,
    fade_in_step: f32,
    fade_out_step: f32,
    channels: usize,
    channel_pos: usize,
    cached_gain: f32,
}

#[cfg(feature = "audio")]
impl BgmEnvelope {
    fn new(sample_rate: u32, channels: u16, mode: Arc<std::sync::atomic::AtomicU8>) -> Self {
        let sr = (sample_rate as usize).max(1);
        let fade_in_frames = (sr * BGM_FADE_IN_MS / 1000).max(1);
        let fade_out_frames = (sr * BGM_FADE_OUT_MS / 1000).max(1);
        Self {
            mode,
            progress: 0.0,
            fade_in_step: 1.0 / fade_in_frames as f32,
            fade_out_step: 1.0 / fade_out_frames as f32,
            channels: usize::from(channels.max(1)),
            channel_pos: 0,
            cached_gain: 0.0,
        }
    }

    #[inline]
    fn next_gain(&mut self) -> Option<f32> {
        use std::sync::atomic::Ordering;
        if self.channel_pos == 0 {
            let mode = self.mode.load(Ordering::Relaxed);
            if mode == BGM_ENV_FADE_OUT_STOP {
                self.progress = (self.progress - self.fade_out_step).max(0.0);
                if self.progress <= 0.0 {
                    return None;
                }
            } else {
                self.progress = (self.progress + self.fade_in_step).min(1.0);
            }
            self.cached_gain = 0.5 - 0.5 * (std::f32::consts::PI * self.progress).cos();
        }
        self.channel_pos += 1;
        if self.channel_pos >= self.channels {
            self.channel_pos = 0;
        }
        Some(self.cached_gain)
    }
}

/// Gapless looping custom-pack PCM BGM source with smooth reversible raised-cosine fade envelope.
#[cfg(feature = "audio")]
struct BgmLoopSource {
    samples: Arc<[f32]>,
    cursor: usize,
    loop_start: usize,
    loop_end: usize,
    sample_rate: u32,
    channels: u16,
    envelope: BgmEnvelope,
}

#[cfg(feature = "audio")]
impl Iterator for BgmLoopSource {
    type Item = f32;
    fn next(&mut self) -> Option<Self::Item> {
        if self.samples.is_empty() || self.loop_end <= self.loop_start {
            return None;
        }
        let gain = self.envelope.next_gain()?;
        if self.cursor >= self.loop_end {
            self.cursor = self.loop_start;
        }
        let sample = self.samples[self.cursor];
        self.cursor += 1;
        Some(sample * gain)
    }
}

#[cfg(feature = "audio")]
impl rodio::Source for BgmLoopSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> rodio::ChannelCount {
        std::num::NonZero::new(self.channels).unwrap_or(rodio::ChannelCount::MIN)
    }
    fn sample_rate(&self) -> rodio::SampleRate {
        std::num::NonZero::new(self.sample_rate).unwrap_or(rodio::SampleRate::MIN)
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(feature = "audio")]
fn audio_worker_loop(
    rx: &Receiver<AudioCommand>,
    search_dirs: &[PathBuf],
    mut config: AudioConfig,
) {
    use rodio::{ChannelCount, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate, Source};
    use std::num::NonZero;
    use std::sync::atomic::{AtomicU8, Ordering};

    struct PcmBufferSource {
        samples: Arc<[f32]>,
        cursor: usize,
        sample_rate: u32,
        channels: u16,
        gain: f32,
    }

    impl Iterator for PcmBufferSource {
        type Item = f32;
        fn next(&mut self) -> Option<Self::Item> {
            let v = *self.samples.get(self.cursor)?;
            self.cursor += 1;
            Some(v * self.gain)
        }
    }

    impl Source for PcmBufferSource {
        fn current_span_len(&self) -> Option<usize> {
            Some(self.samples.len().saturating_sub(self.cursor))
        }
        fn channels(&self) -> ChannelCount {
            NonZero::new(self.channels).unwrap_or(ChannelCount::MIN)
        }
        fn sample_rate(&self) -> SampleRate {
            NonZero::new(self.sample_rate).unwrap_or(SampleRate::MIN)
        }
        fn total_duration(&self) -> Option<Duration> {
            let frames = self.samples.len() / usize::from(self.channels.max(1));
            Some(Duration::from_secs_f64(
                frames as f64 / f64::from(self.sample_rate.max(1)),
            ))
        }
    }

    struct ActiveOutput {
        device_sink: MixerDeviceSink,
        bgm_sink: Option<Player>,
        bgm_env_mode: Option<Arc<AtomicU8>>,
    }

    let synth_bank = prebuild_synth_bank();
    let mut pack: LoadedAudioPack = load_audio_pack(search_dirs);
    let mut output: Option<ActiveOutput> = None;
    let mut suspend_deadline: Option<Instant> = None;
    let mut board_visible = false;
    let mut board_fading_out = false;
    let mut last_hover_at = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);

    let ensure_output = |out: &mut Option<ActiveOutput>| -> bool {
        if out.is_some() {
            return true;
        }
        if let Ok(mut device_sink) = DeviceSinkBuilder::open_default_sink() {
            device_sink.log_on_drop(false);
            *out = Some(ActiveOutput {
                device_sink,
                bgm_sink: None,
                bgm_env_mode: None,
            });
            true
        } else {
            false
        }
    };

    let fade_out_active_bgm = |out: &mut Option<ActiveOutput>| {
        if let Some(active) = out.as_mut()
            && let Some(mode) = &active.bgm_env_mode
        {
            mode.store(BGM_ENV_FADE_OUT_STOP, Ordering::Relaxed);
        }
    };

    let start_bgm_if_enabled =
        |out: &mut Option<ActiveOutput>, cfg: &AudioConfig, loaded: &LoadedAudioPack| {
            if !bgm_is_audible(cfg) {
                return;
            }
            let Some(bgm) = &loaded.bgm_pcm else {
                return;
            };
            let ch = usize::from(bgm.channels.max(1));
            let aligned_len = (bgm.samples.len() / ch) * ch;
            if aligned_len == 0 {
                return;
            }
            if !ensure_output(out) {
                return;
            }
            let Some(active) = out.as_mut() else {
                return;
            };
            if let Some(prev_mode) = active.bgm_env_mode.take() {
                prev_mode.store(BGM_ENV_FADE_OUT_STOP, Ordering::Relaxed);
            }
            if let Some(old_sink) = active.bgm_sink.take() {
                // Let any in-progress fade-out tail finish cleanly instead of hard-clipping
                old_sink.detach();
            }

            let env_mode = Arc::new(AtomicU8::new(BGM_ENV_ACTIVE));
            let sink = Player::connect_new(active.device_sink.mixer());
            sink.set_volume(effective_bgm_volume(cfg, loaded));

            let raw_start = loaded
                .metadata
                .bgm_loop_start_sample
                .saturating_mul(ch)
                .min(aligned_len);
            let raw_end = loaded
                .metadata
                .bgm_loop_end_sample
                .map_or(aligned_len, |s| s.saturating_mul(ch).min(aligned_len));
            let (loop_start, loop_end) = if raw_end > raw_start {
                (raw_start, raw_end)
            } else {
                (0, aligned_len)
            };
            let src = BgmLoopSource {
                samples: bgm.samples.clone(),
                cursor: 0,
                loop_start,
                loop_end,
                sample_rate: bgm.sample_rate,
                channels: bgm.channels,
                envelope: BgmEnvelope::new(bgm.sample_rate, bgm.channels, env_mode.clone()),
            };
            sink.append(src);
            sink.play();
            active.bgm_sink = Some(sink);
            active.bgm_env_mode = Some(env_mode);
        };

    let restore_or_start_bgm =
        |out: &mut Option<ActiveOutput>, cfg: &AudioConfig, loaded: &LoadedAudioPack| {
            if !bgm_is_audible(cfg) {
                fade_out_active_bgm(out);
                return;
            }
            let mut can_resume_live = false;
            if let Some(active) = out.as_mut()
                && let Some(sink) = &active.bgm_sink
                && !sink.empty()
            {
                if let Some(mode) = &active.bgm_env_mode {
                    mode.store(BGM_ENV_ACTIVE, Ordering::Relaxed);
                }
                sink.set_volume(effective_bgm_volume(cfg, loaded));
                can_resume_live = true;
            }
            if !can_resume_live {
                start_bgm_if_enabled(out, cfg, loaded);
            }
        };

    loop {
        let cmd = if let Some(deadline) = suspend_deadline {
            let now = Instant::now();
            if now >= deadline {
                // Drop OS audio output stream cleanly for 0.0% idle CPU/power draw
                output = None;
                suspend_deadline = None;
                continue;
            }
            match rx.recv_timeout(deadline.saturating_duration_since(now)) {
                Ok(c) => c,
                Err(RecvTimeoutError::Timeout) => {
                    output = None;
                    suspend_deadline = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(c) => c,
                Err(_) => break,
            }
        };

        match cmd {
            AudioCommand::Shutdown => break,

            AudioCommand::ReloadPack => {
                pack = load_audio_pack(search_dirs);
                if board_visible && !board_fading_out {
                    if bgm_is_audible(&config) {
                        start_bgm_if_enabled(&mut output, &config, &pack);
                    } else {
                        fade_out_active_bgm(&mut output);
                    }
                }
            }

            AudioCommand::UpdateConfig(next) => {
                config = next;
                let want_bgm = board_visible && !board_fading_out && bgm_is_audible(&config);
                if want_bgm {
                    suspend_deadline = None;
                    restore_or_start_bgm(&mut output, &config, &pack);
                } else {
                    fade_out_active_bgm(&mut output);
                    if !board_visible && output.is_some() {
                        suspend_deadline = Some(Instant::now() + IDLE_STREAM_SUSPEND_DELAY);
                    }
                }
            }

            AudioCommand::BoardShown => {
                let was_visible = board_visible;
                board_visible = true;
                board_fading_out = false;
                suspend_deadline = None;
                if was_visible {
                    // User interrupted an in-progress dismiss animation: smoothly reverse fade back up
                    restore_or_start_bgm(&mut output, &config, &pack);
                } else {
                    // Fresh LiveArea open: restart from beginning with smooth PS Vita fade-in
                    start_bgm_if_enabled(&mut output, &config, &pack);
                }
            }

            AudioCommand::BoardFadingOut => {
                board_fading_out = true;
                fade_out_active_bgm(&mut output);
            }

            AudioCommand::BoardFadeRestored => {
                if board_visible {
                    board_fading_out = false;
                    suspend_deadline = None;
                    restore_or_start_bgm(&mut output, &config, &pack);
                }
            }

            AudioCommand::BoardHidden => {
                board_visible = false;
                board_fading_out = false;
                fade_out_active_bgm(&mut output);
                // Schedule stream release ~2s after dismiss fade completes
                suspend_deadline = Some(Instant::now() + IDLE_STREAM_SUSPEND_DELAY);
            }

            AudioCommand::PlayCue(cue) => {
                if !config.master_enabled
                    || !config.sfx_enabled
                    || config.sfx_volume <= 0.005
                    || config.source_mode == AudioSourceMode::Muted
                {
                    continue;
                }
                if cue == SoundCue::HoverTick {
                    let now = Instant::now();
                    if now.duration_since(last_hover_at) < HOVER_MIN_INTERVAL {
                        continue;
                    }
                    last_hover_at = now;
                }

                let selected = match config.source_mode {
                    AudioSourceMode::Auto => {
                        pack.sfx_buffers.get(&cue).or_else(|| synth_bank.get(&cue))
                    }
                    AudioSourceMode::SynthOnly => synth_bank.get(&cue),
                    AudioSourceMode::Muted => None,
                };
                let Some(pcm) = selected else {
                    continue;
                };

                if !ensure_output(&mut output) {
                    continue;
                }
                let Some(active) = output.as_ref() else {
                    continue;
                };
                let cue_gain = pack
                    .metadata
                    .cue_gains
                    .get(cue_base_name(cue))
                    .copied()
                    .unwrap_or_else(|| default_cue_gain(cue));
                let src = PcmBufferSource {
                    samples: pcm.samples.clone(),
                    cursor: 0,
                    sample_rate: pcm.sample_rate,
                    channels: pcm.channels,
                    gain: (config.sfx_volume * cue_gain).clamp(0.0, 1.0),
                };
                active.device_sink.mixer().add(src);
                if !board_visible {
                    suspend_deadline = Some(Instant::now() + IDLE_STREAM_SUSPEND_DELAY);
                }
            }
        }
    }
}

#[cfg(not(feature = "audio"))]
fn audio_worker_loop(rx: &Receiver<AudioCommand>, _search_dirs: &[PathBuf], _config: AudioConfig) {
    let _synth = prebuild_synth_bank();
    while let Ok(cmd) = rx.recv() {
        if matches!(cmd, AudioCommand::Shutdown) {
            break;
        }
    }
}

#[cfg(all(test, feature = "audio"))]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    #[test]
    fn bgm_loop_source_wraps_seamlessly_across_loop_bounds() {
        let samples: Arc<[f32]> = Arc::from([0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8]);
        let mode = Arc::new(AtomicU8::new(BGM_ENV_ACTIVE));
        let mut src = BgmLoopSource {
            samples,
            cursor: 0,
            loop_start: 2,
            loop_end: 6,
            sample_rate: 48_000,
            channels: 2,
            envelope: BgmEnvelope::new(48_000, 2, mode),
        };
        src.envelope.progress = 1.0;
        src.envelope.cached_gain = 1.0;

        // Plays intro [0.1, 0.2], then loops [0.3, 0.4, 0.5, 0.6] seamlessly
        let out: Vec<f32> = src.take(10).collect();
        assert_eq!(out, vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.3, 0.4, 0.5, 0.6]);
    }

    #[test]
    fn bgm_envelope_fades_in_reverses_and_terminates_cleanly() {
        let mode = Arc::new(AtomicU8::new(BGM_ENV_ACTIVE));
        let mut env = BgmEnvelope::new(1_000, 2, mode.clone());

        // 500 ms at 1000 Hz = 500 frames (1000 stereo samples)
        let mut prev = 0.0_f32;
        for _ in 0..500 {
            let l = env.next_gain().expect("left gain");
            let r = env.next_gain().expect("right gain");
            assert_eq!(l, r);
            assert!(l >= prev);
            prev = l;
        }
        assert!((prev - 1.0).abs() < 1e-5);

        // Begin fade-out halfway (175 frames of 350ms), then reverse back to ACTIVE mid-fade
        mode.store(BGM_ENV_FADE_OUT_STOP, Ordering::Relaxed);
        let mut mid = 1.0_f32;
        for _ in 0..175 {
            let l = env.next_gain().expect("fading left");
            let r = env.next_gain().expect("fading right");
            assert_eq!(l, r);
            assert!(l <= mid);
            mid = l;
        }
        assert!(mid > 0.3 && mid < 0.7);

        mode.store(BGM_ENV_ACTIVE, Ordering::Relaxed);
        let recovered = env.next_gain().expect("reversed left");
        let _ = env.next_gain().expect("reversed right");
        assert!(recovered > mid);

        // Fade all the way to clean stream termination (None)
        mode.store(BGM_ENV_FADE_OUT_STOP, Ordering::Relaxed);
        let mut steps = 0usize;
        while env.next_gain().is_some() {
            steps += 1;
            assert!(steps < 2_000, "envelope must terminate cleanly");
        }
        assert!(steps > 0);
    }

    #[test]
    fn bgm_audibility_and_gain_respect_modes_and_pack_override() {
        let default_cfg = AudioConfig::from(&VitaSettings::default());
        assert!(!bgm_is_audible(&default_cfg));

        let mut cfg = default_cfg;
        cfg.bgm_enabled = true;
        cfg.source_mode = AudioSourceMode::Auto;
        assert!(bgm_is_audible(&cfg));

        // Embedded BGM also plays when SFX are set to Built-in Synth
        cfg.source_mode = AudioSourceMode::SynthOnly;
        assert!(bgm_is_audible(&cfg));

        // Muted or master-disabled silences BGM
        cfg.source_mode = AudioSourceMode::Muted;
        assert!(!bgm_is_audible(&cfg));
        cfg.source_mode = AudioSourceMode::Auto;
        cfg.master_enabled = false;
        assert!(!bgm_is_audible(&cfg));

        // Gain calibration respects audio_pack.json bgm_gain
        cfg.master_enabled = true;
        cfg.bgm_volume = 0.6;
        let mut pack = LoadedAudioPack::default();
        assert!((effective_bgm_volume(&cfg, &pack) - 0.6 * pack.metadata.bgm_gain).abs() < 1e-6);
        pack.metadata.bgm_gain = 1.0;
        assert!((effective_bgm_volume(&cfg, &pack) - 0.6).abs() < 1e-6);
    }
}
