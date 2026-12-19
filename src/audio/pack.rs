use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

#[cfg(feature = "audio")]
use crate::audio::synth::{SYNTH_CHANNELS, SYNTH_SAMPLE_RATE};
use crate::engine::physics::SoundCue;

const AUDIO_EXTS: [&str; 4] = ["ogg", "wav", "flac", "mp3"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioPackMetadata {
    pub schema_version: u32,
    pub bgm_loop_start_sample: usize,
    pub bgm_loop_end_sample: Option<usize>,
    pub bgm_gain: f32,
    pub cue_gains: HashMap<String, f32>,
}

impl Default for AudioPackMetadata {
    fn default() -> Self {
        Self {
            schema_version: 1,
            bgm_loop_start_sample: 0,
            bgm_loop_end_sample: None,
            bgm_gain: 0.70,
            cue_gains: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PredecodedPcm {
    pub samples: Arc<[f32]>,
    pub sample_rate: u32,
    pub channels: u16,
}

#[derive(Debug, Clone, Default)]
pub struct LoadedAudioPack {
    pub metadata: AudioPackMetadata,
    pub bgm_pcm: Option<PredecodedPcm>,
    pub sfx_buffers: HashMap<SoundCue, PredecodedPcm>,
    pub detected_dir: Option<PathBuf>,
}

#[must_use]
pub const fn cue_base_name(cue: SoundCue) -> &'static str {
    match cue {
        SoundCue::OpenBoard => "sfx_open",
        SoundCue::DismissBoard => "sfx_close",
        SoundCue::HoverTick => "sfx_hover",
        SoundCue::PageTurn => "sfx_page",
        SoundCue::BubblePick => "sfx_pickup",
        SoundCue::BubbleDrop => "sfx_drop",
        SoundCue::BubbleLaunch => "sfx_launch_spin",
        SoundCue::FlyOutWhoosh => "sfx_launch_burst",
        SoundCue::CancelWait => "sfx_cancel",
        SoundCue::FolderOpen => "sfx_folder_open",
        SoundCue::FolderClose => "sfx_folder_close",
        SoundCue::FolderCreate => "sfx_folder_create",
        SoundCue::EditModeToggle => "sfx_edit_mode",
    }
}

/// Scans `<config_dir>/audio/` and `<exe_dir>/assets/audio/` off-main-thread and pre-decodes
/// all detected SFX and BGM assets into shared stereo `Arc<[f32]>` PCM buffers.
#[must_use]
pub fn load_audio_pack(search_dirs: &[PathBuf]) -> LoadedAudioPack {
    let mut pack = LoadedAudioPack::default();

    for dir in search_dirs {
        if !dir.is_dir() {
            continue;
        }
        let meta_path = dir.join("audio_pack.json");
        if let Ok(raw) = fs::read_to_string(&meta_path)
            && let Ok(meta) = serde_json::from_str::<AudioPackMetadata>(&raw)
        {
            pack.metadata = meta;
            pack.detected_dir = Some(dir.clone());
            break;
        }
    }

    if let Some(bgm_path) = find_cue_file(search_dirs, "bgm") {
        if pack.detected_dir.is_none() {
            pack.detected_dir = bgm_path.parent().map(Path::to_path_buf);
        }
        pack.bgm_pcm = decode_audio_file_to_pcm(&bgm_path);
    }

    let all_cues = [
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

    for cue in all_cues {
        if let Some(path) = find_cue_file(search_dirs, cue_base_name(cue)) {
            if pack.detected_dir.is_none() {
                pack.detected_dir = path.parent().map(Path::to_path_buf);
            }
            if let Some(pcm) = decode_audio_file_to_pcm(&path) {
                pack.sfx_buffers.insert(cue, pcm);
            }
        }
    }

    pack
}

fn find_cue_file(search_dirs: &[PathBuf], base_name: &str) -> Option<PathBuf> {
    for dir in search_dirs {
        if !dir.is_dir() {
            continue;
        }
        for ext in AUDIO_EXTS {
            let candidate = dir.join(format!("{base_name}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(feature = "audio")]
fn decode_audio_file_to_pcm(path: &Path) -> Option<PredecodedPcm> {
    use rodio::{Decoder, Source};
    let file = fs::File::open(path).ok()?;
    let reader = std::io::BufReader::new(file);
    let decoder = Decoder::new(reader).ok()?;
    let sample_rate = decoder.sample_rate().get();
    let channels = decoder.channels().get();
    let raw_samples: Vec<f32> = decoder.collect();
    if raw_samples.is_empty() {
        return None;
    }

    // Normalize to stereo interleaved PCM so SFX & BGM mix uniformly
    let stereo = if channels == 1 {
        let mut s = Vec::with_capacity(raw_samples.len() * 2);
        for v in raw_samples {
            s.push(v);
            s.push(v);
        }
        s
    } else if channels == 2 {
        raw_samples
    } else {
        let ch = channels as usize;
        let mut s = Vec::with_capacity((raw_samples.len() / ch) * 2);
        for frame in raw_samples.chunks_exact(ch) {
            s.push(frame[0]);
            s.push(frame[1]);
        }
        s
    };

    Some(PredecodedPcm {
        samples: Arc::from(stereo),
        sample_rate: if sample_rate > 0 {
            sample_rate
        } else {
            SYNTH_SAMPLE_RATE
        },
        channels: SYNTH_CHANNELS,
    })
}

#[cfg(not(feature = "audio"))]
fn decode_audio_file_to_pcm(_path: &Path) -> Option<PredecodedPcm> {
    None
}
