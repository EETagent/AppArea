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
fn sanitize_wav_header(data: &mut [u8]) -> bool {
    const EXT_GUID_TAIL: &[u8; 14] = b"\x00\x00\x00\x00\x10\x00\x80\x00\x00\xAA\x00\x38\x9B\x71";
    let u16_le = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_le = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);

    if data.len() < 12 || &data[..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return false;
    }

    let mut patched = false;
    let max_riff = u32::try_from(data.len() - 8).unwrap_or(u32::MAX);
    let mut riff_size = u32_le(data, 4);
    if riff_size == 0 || riff_size > max_riff {
        riff_size = max_riff;
        data[4..8].copy_from_slice(&riff_size.to_le_bytes());
        patched = true;
    }

    let (mut pos, mut frame_align) = (12usize, 0usize);
    while data.len() - pos >= 8 {
        let is_fmt = &data[pos..pos + 4] == b"fmt ";
        let is_data = &data[pos..pos + 4] == b"data";
        let raw_size = u32_le(data, pos + 4);
        let body = pos + 8;
        let remaining = data.len() - body;

        if is_fmt && raw_size >= 16 && remaining >= 16 {
            let fmt = &mut data[body..body + (raw_size as usize).min(remaining)];
            let tag = u16_le(fmt, 0);
            let uncompressed = matches!(tag, 1 | 3 | 6 | 7)
                || (tag == 0xFFFE
                    && fmt.len() >= 40
                    && &fmt[26..40] == EXT_GUID_TAIL
                    && matches!(u16_le(fmt, 24), 1 | 3 | 6 | 7));
            if uncompressed
                && let Some(align) = u16_le(fmt, 2).checked_mul(u16_le(fmt, 14).div_ceil(8))
                && align > 0
            {
                frame_align = usize::from(align);
                if u16_le(fmt, 12) != align {
                    fmt[12..14].copy_from_slice(&align.to_le_bytes());
                    patched = true;
                }
                if let Some(rate) = u32_le(fmt, 4).checked_mul(u32::from(align))
                    && rate > 0
                    && u32_le(fmt, 8) != rate
                {
                    fmt[8..12].copy_from_slice(&rate.to_le_bytes());
                    patched = true;
                }
            }
        } else if is_data {
            let effective = if u64::from(raw_size) > remaining as u64 {
                let aligned = if frame_align > 0 {
                    remaining - (remaining % frame_align)
                } else {
                    remaining
                };
                let clamped = u32::try_from(aligned).unwrap_or(u32::MAX);
                data[pos + 4..pos + 8].copy_from_slice(&clamped.to_le_bytes());
                patched = true;
                clamped
            } else {
                raw_size
            };
            let end_rel = (body - 8).saturating_add(effective as usize);
            if end_rel > riff_size as usize {
                riff_size = u32::try_from(end_rel.min(data.len() - 8)).unwrap_or(u32::MAX);
                data[4..8].copy_from_slice(&riff_size.to_le_bytes());
                patched = true;
            }
        }

        let Some(next) = (raw_size as usize)
            .checked_add((raw_size & 1) as usize)
            .and_then(|step| body.checked_add(step))
            .filter(|&n| n <= data.len())
        else {
            break;
        };
        pos = next;
    }

    patched
}

#[cfg(feature = "audio")]
fn decode_audio_file_to_pcm(path: &Path) -> Option<PredecodedPcm> {
    let res = if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
    {
        fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|mut bytes| {
                if sanitize_wav_header(&mut bytes) {
                    tracing::warn!(
                        path = %path.display(),
                        "Repaired malformed WAV header in memory"
                    );
                }
                decode_reader_to_pcm(std::io::Cursor::new(bytes))
            })
    } else {
        fs::File::open(path)
            .map_err(|e| e.to_string())
            .and_then(|file| decode_reader_to_pcm(std::io::BufReader::new(file)))
    };
    match res {
        Ok(pcm) => Some(pcm),
        Err(err) => {
            tracing::warn!(path = %path.display(), %err, "Failed to decode audio file");
            None
        }
    }
}

#[cfg(feature = "audio")]
fn decode_reader_to_pcm<R: std::io::Read + std::io::Seek + Send + Sync + 'static>(
    reader: R,
) -> Result<PredecodedPcm, String> {
    use rodio::{Decoder, Source};
    let decoder = Decoder::new(reader).map_err(|e| e.to_string())?;
    let sample_rate = decoder.sample_rate().get();
    let channels = decoder.channels().get();
    let raw_samples: Vec<f32> = decoder
        .map(|v| {
            if v.is_finite() {
                v.clamp(-4.0, 4.0)
            } else {
                0.0
            }
        })
        .collect();
    if raw_samples.is_empty() {
        return Err("decoded zero samples".to_owned());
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

    Ok(PredecodedPcm {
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

#[cfg(all(test, feature = "audio"))]
mod tests {
    use super::*;

    fn build_pcm16_wav(
        channels: u16,
        sample_rate: u32,
        block_align: u16,
        byte_rate: u32,
        samples: &[i16],
    ) -> Vec<u8> {
        let data_len = (samples.len() * 2) as u32;
        let mut buf = Vec::with_capacity(44 + data_len as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_len).to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // WAVE_FORMAT_PCM
        buf.extend_from_slice(&channels.to_le_bytes());
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&byte_rate.to_le_bytes());
        buf.extend_from_slice(&block_align.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_len.to_le_bytes());
        for &s in samples {
            buf.extend_from_slice(&s.to_le_bytes());
        }
        buf
    }

    #[test]
    fn repairs_bad_pcm_block_align_without_symphonia_truncation() {
        // 16,384 mono 16-bit frames (32,768 B) spans multiple symphonia packets when block_align=16
        let frames = 16_384usize;
        let samples: Vec<i16> = (0..frames).map(|i| ((i * 73) % 20_000) as i16).collect();
        let broken = build_pcm16_wav(1, 44_100, 16, 44_100 * 16, &samples);

        // Confirm raw symphonia via rodio drops ~87.5% when block_align == 16 instead of 2
        let raw_decoded: Vec<f32> = rodio::Decoder::new(std::io::Cursor::new(broken.clone()))
            .expect("raw wav opens")
            .collect();
        assert!(
            raw_decoded.len() < frames / 4,
            "expected broken WAV to truncate, got {} samples",
            raw_decoded.len()
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let wav_path = dir.path().join("sfx_launch_spin.wav");
        fs::write(&wav_path, &broken).expect("write broken wav");

        let pcm = decode_audio_file_to_pcm(&wav_path).expect("repaired wav decodes");
        assert_eq!(pcm.sample_rate, 44_100);
        assert_eq!(pcm.channels, 2);
        // Mono frames normalized to stereo => frames * 2 samples, zero truncation
        assert_eq!(pcm.samples.len(), frames * 2);
        let expected_last = f32::from(*samples.last().expect("last sample")) / 32_768.0;
        assert!((pcm.samples[pcm.samples.len() - 1] - expected_last).abs() < 1e-4);
    }

    #[test]
    fn repairs_extensible_pcm_and_ignores_compressed_adpcm() {
        let frames = 256usize;
        let data_len = (frames * 2) as u32;
        let mut ext_wav = Vec::new();
        ext_wav.extend_from_slice(b"RIFF");
        ext_wav.extend_from_slice(&(60 + data_len).to_le_bytes());
        ext_wav.extend_from_slice(b"WAVE");
        ext_wav.extend_from_slice(b"fmt ");
        ext_wav.extend_from_slice(&40u32.to_le_bytes());
        ext_wav.extend_from_slice(&0xFFFEu16.to_le_bytes()); // WAVE_FORMAT_EXTENSIBLE
        ext_wav.extend_from_slice(&1u16.to_le_bytes());
        ext_wav.extend_from_slice(&48_000u32.to_le_bytes());
        ext_wav.extend_from_slice(&(48_000u32 * 16).to_le_bytes());
        ext_wav.extend_from_slice(&16u16.to_le_bytes()); // bad block_align
        ext_wav.extend_from_slice(&16u16.to_le_bytes());
        ext_wav.extend_from_slice(&22u16.to_le_bytes()); // cbSize
        ext_wav.extend_from_slice(&16u16.to_le_bytes()); // wValidBitsPerSample
        ext_wav.extend_from_slice(&4u32.to_le_bytes()); // dwChannelMask (FC)
        ext_wav.extend_from_slice(&1u16.to_le_bytes()); // KSDATAFORMAT_SUBTYPE_PCM
        ext_wav.extend_from_slice(b"\x00\x00\x00\x00\x10\x00\x80\x00\x00\xAA\x00\x38\x9B\x71");
        ext_wav.extend_from_slice(b"data");
        ext_wav.extend_from_slice(&data_len.to_le_bytes());
        ext_wav.resize(ext_wav.len() + data_len as usize, 0);

        assert!(sanitize_wav_header(&mut ext_wav));
        assert_eq!(u16::from_le_bytes([ext_wav[32], ext_wav[33]]), 2);
        assert_eq!(
            u32::from_le_bytes([ext_wav[28], ext_wav[29], ext_wav[30], ext_wav[31]]),
            96_000
        );
        let ext_pcm = decode_reader_to_pcm(std::io::Cursor::new(ext_wav)).expect("ext decodes");
        assert_eq!(ext_pcm.samples.len(), frames * 2);

        // Compressed codec (IMA-ADPCM tag 0x0011): block_align=256 must NOT be overwritten
        let mut adpcm = build_pcm16_wav(1, 44_100, 256, 22_050, &[0; 128]);
        adpcm[20..22].copy_from_slice(&0x0011u16.to_le_bytes());
        assert!(!sanitize_wav_header(&mut adpcm));
        assert_eq!(u16::from_le_bytes([adpcm[32], adpcm[33]]), 256);
    }

    #[test]
    fn clamps_oversized_riff_and_data_chunks_and_preserves_trailing_metadata() {
        // Oversized 0xFFFF_FFFF RIFF & data headers with 1 stray truncated trailing byte
        let mut streamed = build_pcm16_wav(2, 48_000, 4, 192_000, &[1000, -1000, 2000, -2000]);
        streamed[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        streamed[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
        streamed.push(0xAA); // partial trailing byte -> should frame-align down to 8 bytes (2 stereo frames)

        assert!(sanitize_wav_header(&mut streamed));
        let patched_riff = u32::from_le_bytes([streamed[4], streamed[5], streamed[6], streamed[7]]);
        let patched_data =
            u32::from_le_bytes([streamed[40], streamed[41], streamed[42], streamed[43]]);
        assert_eq!(patched_riff as usize, streamed.len() - 8);
        assert_eq!(patched_data, 8);

        let pcm = decode_reader_to_pcm(std::io::Cursor::new(streamed)).expect("clamped decodes");
        assert_eq!(pcm.samples.len(), 4);

        // Undersized RIFF size (e.g., forgot to add data bytes) gets expanded to cover valid data
        let mut undersized_riff =
            build_pcm16_wav(2, 48_000, 4, 192_000, &[1000, -1000, 2000, -2000]);
        undersized_riff[4..8].copy_from_slice(&36u32.to_le_bytes());
        assert!(sanitize_wav_header(&mut undersized_riff));
        assert_eq!(
            u32::from_le_bytes([
                undersized_riff[4],
                undersized_riff[5],
                undersized_riff[6],
                undersized_riff[7]
            ]) as usize,
            undersized_riff.len() - 8
        );

        // Valid WAV followed by trailing LIST chunk must remain untouched and not decode LIST bytes
        let mut with_meta = build_pcm16_wav(2, 48_000, 4, 192_000, &[500, -500, 750, -750]);
        with_meta.extend_from_slice(b"LIST");
        with_meta.extend_from_slice(&8u32.to_le_bytes());
        with_meta.extend_from_slice(b"INFOtest");
        let total_riff = (with_meta.len() - 8) as u32;
        with_meta[4..8].copy_from_slice(&total_riff.to_le_bytes());

        assert!(!sanitize_wav_header(&mut with_meta));
        let pcm_meta =
            decode_reader_to_pcm(std::io::Cursor::new(with_meta)).expect("meta wav decodes");
        assert_eq!(pcm_meta.samples.len(), 4);
    }

    #[test]
    fn sanitizes_non_finite_and_extreme_float_pcm_samples() {
        let bad_samples: [f32; 4] = [0.5, f32::NAN, f32::INFINITY, -1e12];
        let data_len = (bad_samples.len() * 4) as u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&3u16.to_le_bytes()); // WAVE_FORMAT_IEEE_FLOAT
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&(48_000u32 * 8).to_le_bytes());
        wav.extend_from_slice(&8u16.to_le_bytes());
        wav.extend_from_slice(&32u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        for s in bad_samples {
            wav.extend_from_slice(&s.to_le_bytes());
        }

        let pcm = decode_reader_to_pcm(std::io::Cursor::new(wav)).expect("float wav decodes");
        assert_eq!(pcm.samples.as_ref(), &[0.5, 0.0, 0.0, -4.0]);

        // Unreadable/corrupt file returns None cleanly (and logs warning)
        let dir = tempfile::tempdir().expect("tempdir");
        let corrupt = dir.path().join("sfx_open.ogg");
        fs::write(&corrupt, b"not a valid ogg stream").expect("write corrupt");
        assert!(decode_audio_file_to_pcm(&corrupt).is_none());
    }
}
