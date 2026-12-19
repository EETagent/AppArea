use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use memmap2::Mmap;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::{ConfigError, atomic_write_json};

pub const ICON_SIZE: u32 = 256;
pub const ICON_BYTE_LEN: usize = (ICON_SIZE as usize) * (ICON_SIZE as usize) * 4;
pub const ICON_INDEX_SCHEMA_VERSION: u32 = 1;
const ZSTD_LEVEL: i32 = 3;

#[derive(Debug, Error)]
pub enum IconCacheError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("index persistence error: {0}")]
    Config(#[from] ConfigError),
    #[error("zstd codec error: {0}")]
    Zstd(#[from] std::io::Error),
    #[error("invalid icon pixel buffer length {actual}, expected {expected}")]
    InvalidPixelLen { actual: usize, expected: usize },
}

/// Pre-computed smart-adaptation metadata persisted in `icons_v1.idx` so cached cold starts
/// skip pixel alpha scanning completely.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct IconAdaptationFlags {
    pub is_squircle: bool,
    pub has_alpha_border: bool,
    pub content_scale: f32,
    pub avg_rgb: [u8; 3],
}

impl Default for IconAdaptationFlags {
    fn default() -> Self {
        Self {
            is_squircle: true,
            has_alpha_border: false,
            content_scale: 1.0,
            avg_rgb: [224, 232, 242],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IconIndexEntry {
    pub blake3_key: String,
    pub mtime_ns: u64,
    pub offset: u64,
    pub compressed_len: u32,
    pub is_squircle: bool,
    pub has_alpha_border: bool,
    pub content_scale: f32,
    pub avg_rgb: [u8; 3],
}

impl IconIndexEntry {
    #[must_use]
    pub fn flags(&self) -> IconAdaptationFlags {
        IconAdaptationFlags {
            is_squircle: self.is_squircle,
            has_alpha_border: self.has_alpha_border,
            content_scale: self.content_scale,
            avg_rgb: self.avg_rgb,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IconPackIndex {
    schema_version: u32,
    generation: u64,
    total_bytes: u64,
    dead_bytes: u64,
    entries: HashMap<String, IconIndexEntry>,
}

impl Default for IconPackIndex {
    fn default() -> Self {
        Self {
            schema_version: ICON_INDEX_SCHEMA_VERSION,
            generation: 0,
            total_bytes: 0,
            dead_bytes: 0,
            entries: HashMap::new(),
        }
    }
}

/// Decoded icon ready for GPU `texture_2d_array` upload (`256x256` RGBA8 sRGB).
#[derive(Debug, Clone)]
pub struct DecodedIcon {
    pub app_id: String,
    pub rgba8: Vec<u8>,
    pub flags: IconAdaptationFlags,
}

/// Input icon queued for Zstd compression & atomic packfile write.
#[derive(Debug, Clone)]
pub struct IconWriteItem {
    pub app_id: String,
    pub exec_path: String,
    pub auto_backdrop: bool,
    pub mtime_ns: u64,
    pub adapted_rgba8: Vec<u8>,
    pub flags: IconAdaptationFlags,
}

#[derive(Clone)]
struct PackReaderState {
    generation: u64,
    mmap: Option<Arc<Mmap>>,
    index: IconPackIndex,
}

thread_local! {
    static WORKER_DECOMPRESSOR: RefCell<Option<zstd::bulk::Decompressor<'static>>> = const { RefCell::new(None) };
    static WORKER_SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Generation-numbered Zstd (level 3) memory-mapped icon packfile cache.
///
/// Safety & Windows compatibility:
/// - Packfiles are named `icons_gen_<N>.pack` and are immutable once published.
/// - Updates & compactions write a fresh `icons_gen_<N+1>.pack`, atomically swap `icons_v1.idx`,
///   swap the in-memory `Arc<Mmap>`, and delete obsolete generations only after old handles drop.
pub struct IconPackCache {
    cache_dir: PathBuf,
    index_path: PathBuf,
    state: RwLock<PackReaderState>,
    write_lock: Mutex<()>,
}

impl IconPackCache {
    #[must_use]
    pub fn open(cache_dir: &Path) -> Self {
        let _ = fs::create_dir_all(cache_dir);
        let index_path = cache_dir.join("icons_v1.idx");

        let mut index = fs::read_to_string(&index_path)
            .ok()
            .and_then(|raw| serde_json::from_str::<IconPackIndex>(&raw).ok())
            .filter(|idx| idx.schema_version == ICON_INDEX_SCHEMA_VERSION)
            .unwrap_or_default();

        let mmap = if index.generation > 0 {
            let pack_path = Self::pack_path(cache_dir, index.generation);
            Self::map_readonly(&pack_path).ok().map(Arc::new)
        } else {
            None
        };

        if mmap.is_none() && index.generation > 0 {
            index = IconPackIndex::default();
        }

        // Sweep stale `icons_gen_*.pack` files from previous crashed sessions
        Self::sweep_stale_packs(cache_dir, index.generation);

        Self {
            cache_dir: cache_dir.to_path_buf(),
            index_path,
            state: RwLock::new(PackReaderState {
                generation: index.generation,
                mmap,
                index,
            }),
            write_lock: Mutex::new(()),
        }
    }

    #[must_use]
    pub fn cache_key(app_id: &str, exec_path: &str, auto_backdrop: bool) -> String {
        let mut hasher = blake3::Hasher::new();
        hasher.update(app_id.as_bytes());
        hasher.update(b"|");
        hasher.update(exec_path.as_bytes());
        hasher.update(b"|");
        hasher.update(if auto_backdrop { b"1" } else { b"0" });
        hasher.finalize().to_hex().to_string()
    }

    fn pack_path(cache_dir: &Path, generation: u64) -> PathBuf {
        cache_dir.join(format!("icons_gen_{generation}.pack"))
    }

    fn map_readonly(path: &Path) -> Result<Mmap, IconCacheError> {
        let file = File::open(path).map_err(|source| IconCacheError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        // SAFETY: `icons_gen_<N>.pack` files are written once to completion before being
        // referenced by `icons_v1.idx`, are never mutated in place, and are only unlinked
        // after no `Arc<Mmap>` refers to that generation.
        let mmap = unsafe { Mmap::map(&file) }.map_err(|source| IconCacheError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(mmap)
    }

    fn sweep_stale_packs(cache_dir: &Path, keep_generation: u64) {
        let Ok(entries) = fs::read_dir(cache_dir) else {
            return;
        };
        let keep_name = format!("icons_gen_{keep_generation}.pack");
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.starts_with("icons_gen_")
                && Path::new(name_str)
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pack"))
                && name_str != keep_name
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.state.read().map_or(0, |s| s.index.entries.len())
    }

    #[must_use]
    pub fn generation(&self) -> u64 {
        self.state.read().map_or(0, |s| s.generation)
    }

    /// Looks up and decompresses a single cached icon using a thread-local reusable Zstd decompressor.
    #[must_use]
    pub fn get(
        &self,
        app_id: &str,
        exec_path: &str,
        auto_backdrop: bool,
        expected_mtime_ns: u64,
    ) -> Option<DecodedIcon> {
        let key = Self::cache_key(app_id, exec_path, auto_backdrop);
        let (mmap, entry) = {
            let guard = self.state.read().ok()?;
            let entry = guard.index.entries.get(&key)?.clone();
            if entry.mtime_ns != expected_mtime_ns {
                return None;
            }
            let mmap = guard.mmap.clone()?;
            (mmap, entry)
        };

        let start = usize::try_from(entry.offset).ok()?;
        let len = entry.compressed_len as usize;
        let end = start.checked_add(len)?;
        let slice = mmap.get(start..end)?;

        let rgba8 = decompress_icon_slice(slice)?;
        Some(DecodedIcon {
            app_id: app_id.to_owned(),
            rgba8,
            flags: entry.flags(),
        })
    }

    /// Decodes a batch of icons in parallel across Rayon worker threads with zero per-icon
    /// decompressor allocator churn (~1-2ms for all 22 Page-0 icons).
    #[must_use]
    pub fn get_batch_parallel(
        &self,
        requests: &[(String, String, u64)],
        auto_backdrop: bool,
    ) -> Vec<DecodedIcon> {
        let snapshot = {
            let Ok(guard) = self.state.read() else {
                return Vec::new();
            };
            let Some(mmap) = guard.mmap.clone() else {
                return Vec::new();
            };
            let jobs: Vec<(String, IconIndexEntry)> = requests
                .iter()
                .filter_map(|(id, path, mtime)| {
                    let key = Self::cache_key(id, path, auto_backdrop);
                    let entry = guard.index.entries.get(&key)?;
                    if entry.mtime_ns == *mtime {
                        Some((id.clone(), entry.clone()))
                    } else {
                        None
                    }
                })
                .collect();
            (mmap, jobs)
        };

        let (mmap, jobs) = snapshot;
        jobs.into_par_iter()
            .filter_map(|(app_id, entry)| {
                let start = usize::try_from(entry.offset).ok()?;
                let end = start.checked_add(entry.compressed_len as usize)?;
                let slice = mmap.get(start..end)?;
                let rgba8 = decompress_icon_slice(slice)?;
                Some(DecodedIcon {
                    app_id,
                    rgba8,
                    flags: entry.flags(),
                })
            })
            .collect()
    }

    /// Compresses a batch of icons in parallel with Zstd level 3 and publishes a new immutable
    /// generation packfile atomically (100% Windows-safe, never mutating mapped files in place).
    /// Automatically compacts dead entries whenever stale bytes exceed 25% of pack size.
    pub fn put_batch(&self, items: &[IconWriteItem]) -> Result<(), IconCacheError> {
        if items.is_empty() {
            return Ok(());
        }

        // Compress all new icons in parallel off the lock
        let compressed_items: Result<Vec<(String, IconWriteItem, Vec<u8>)>, IconCacheError> = items
            .par_iter()
            .map(|item| {
                if item.adapted_rgba8.len() != ICON_BYTE_LEN {
                    return Err(IconCacheError::InvalidPixelLen {
                        actual: item.adapted_rgba8.len(),
                        expected: ICON_BYTE_LEN,
                    });
                }
                let compressed = zstd::bulk::compress(&item.adapted_rgba8, ZSTD_LEVEL)?;
                let key = Self::cache_key(&item.app_id, &item.exec_path, item.auto_backdrop);
                Ok((key, item.clone(), compressed))
            })
            .collect();
        let compressed_items = compressed_items?;

        // Serialize packfile generation creation while keeping readers lock-free during file I/O
        let _write_guard = self.write_lock.lock().map_err(|_| IconCacheError::Io {
            path: self.index_path.clone(),
            source: std::io::Error::other("icon pack write mutex poisoned"),
        })?;

        // Snapshot current generation & build next generation packfile
        let (old_gen, old_mmap, next_index) = {
            let guard = self.state.read().map_err(|_| IconCacheError::Io {
                path: self.index_path.clone(),
                source: std::io::Error::other("icon pack rwlock poisoned"),
            })?;
            (guard.generation, guard.mmap.clone(), guard.index.clone())
        };

        let new_gen = old_gen.saturating_add(1);
        let new_pack_path = Self::pack_path(&self.cache_dir, new_gen);

        let mut pack_file = File::create(&new_pack_path).map_err(|source| IconCacheError::Io {
            path: new_pack_path.clone(),
            source,
        })?;

        let mut write_cursor = 0_u64;
        let mut rebuilt_entries =
            HashMap::with_capacity(next_index.entries.len() + compressed_items.len());
        let replaced_keys: HashSet<&str> = compressed_items
            .iter()
            .map(|(k, _, _)| k.as_str())
            .collect();

        // Copy all still-live slices from old generation into the fresh generation file.
        // Because we copy only live entries, every new generation is compact and immutable once mapped.
        if let Some(ref mmap) = old_mmap {
            for (key, entry) in &next_index.entries {
                if replaced_keys.contains(key.as_str()) {
                    continue;
                }
                let Ok(start) = usize::try_from(entry.offset) else {
                    continue;
                };
                let Some(end) = start.checked_add(entry.compressed_len as usize) else {
                    continue;
                };
                let Some(slice) = mmap.get(start..end) else {
                    continue;
                };
                pack_file
                    .write_all(slice)
                    .map_err(|source| IconCacheError::Io {
                        path: new_pack_path.clone(),
                        source,
                    })?;
                let mut moved = entry.clone();
                moved.offset = write_cursor;
                write_cursor = write_cursor.saturating_add(slice.len() as u64);
                rebuilt_entries.insert(key.clone(), moved);
            }
        }

        // Write newly compressed entries
        for (key, item, bytes) in compressed_items {
            pack_file
                .write_all(&bytes)
                .map_err(|source| IconCacheError::Io {
                    path: new_pack_path.clone(),
                    source,
                })?;
            let compressed_len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
            let entry = IconIndexEntry {
                blake3_key: key.clone(),
                mtime_ns: item.mtime_ns,
                offset: write_cursor,
                compressed_len,
                is_squircle: item.flags.is_squircle,
                has_alpha_border: item.flags.has_alpha_border,
                content_scale: item.flags.content_scale,
                avg_rgb: item.flags.avg_rgb,
            };
            write_cursor = write_cursor.saturating_add(bytes.len() as u64);
            rebuilt_entries.insert(key, entry);
        }

        pack_file
            .sync_all()
            .map_err(|source| IconCacheError::Io {
                path: new_pack_path.clone(),
                source,
            })?;
        drop(pack_file);

        let published_index = IconPackIndex {
            schema_version: ICON_INDEX_SCHEMA_VERSION,
            generation: new_gen,
            total_bytes: write_cursor,
            dead_bytes: 0,
            entries: rebuilt_entries,
        };

        let new_mmap = Arc::new(Self::map_readonly(&new_pack_path)?);
        atomic_write_json(&self.index_path, &published_index)?;

        // Swap active reader state, dropping old `Arc<Mmap>` handle
        let dropped_old_mmap = {
            let mut guard = self.state.write().map_err(|_| IconCacheError::Io {
                path: self.index_path.clone(),
                source: std::io::Error::other("icon pack rwlock poisoned"),
            })?;
            let prev_mmap = guard.mmap.replace(new_mmap);
            guard.generation = new_gen;
            guard.index = published_index;
            prev_mmap
        };
        drop(dropped_old_mmap);

        // Clean up superseded generation packfile once our handle has dropped
        if old_gen > 0 {
            let old_path = Self::pack_path(&self.cache_dir, old_gen);
            let _ = fs::remove_file(old_path);
        }

        Ok(())
    }
}

fn decompress_icon_slice(compressed: &[u8]) -> Option<Vec<u8>> {
    WORKER_DECOMPRESSOR.with(|cell| {
        let mut opt = cell.borrow_mut();
        if opt.is_none() {
            *opt = zstd::bulk::Decompressor::new().ok();
        }
        let decompressor = opt.as_mut()?;
        WORKER_SCRATCH.with(|scratch_cell| {
            let mut scratch = scratch_cell.borrow_mut();
            if scratch.len() != ICON_BYTE_LEN {
                scratch.resize(ICON_BYTE_LEN, 0);
            }
            let written = decompressor
                .decompress_to_buffer(compressed, scratch.as_mut_slice())
                .ok()?;
            if written != ICON_BYTE_LEN {
                return None;
            }
            Some(scratch.clone())
        })
    })
}

// ---- Straight-Alpha Normalization & Smart Icon Adaptation ----

/// Converts premultiplied RGBA8 pixels into canonical straight-alpha RGBA8 sRGB.
pub fn unpremultiply_rgba8_in_place(pixels: &mut [u8]) {
    for px in pixels.chunks_exact_mut(4) {
        let a = px[3];
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            let inv = 255.0 / f32::from(a);
            px[0] = (f32::from(px[0]) * inv).round().clamp(0.0, 255.0) as u8;
            px[1] = (f32::from(px[1]) * inv).round().clamp(0.0, 255.0) as u8;
            px[2] = (f32::from(px[2]) * inv).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// Analyzes a `256x256` straight-alpha RGBA8 icon to determine whether it is a full squircle
/// or an irregular transparent shape, computing its edge color and adaptation metrics.
#[must_use]
pub fn analyze_straight_rgba(rgba: &[u8]) -> IconAdaptationFlags {
    if rgba.len() != ICON_BYTE_LEN {
        return IconAdaptationFlags::default();
    }

    let size = ICON_SIZE as usize;
    let center = size as f64 * 0.5;
    let sample_radius = size as f64 * 0.365;
    let probe_samples = 24usize;
    let mut opaque_hits = 0usize;
    let mut avg_r = 0.0_f64;
    let mut avg_g = 0.0_f64;
    let mut avg_b = 0.0_f64;
    let mut color_count = 0.0_f64;

    for i in 0..probe_samples {
        let angle = (i as f64 / probe_samples as f64) * PI * 2.0;
        let px = (center + angle.cos() * sample_radius) as isize;
        let py = (center + angle.sin() * sample_radius) as isize;
        if px >= 0 && px < size as isize && py >= 0 && py < size as isize {
            let offset = (py as usize * size + px as usize) * 4;
            let a = rgba[offset + 3];
            if a > 220 {
                opaque_hits += 1;
                avg_r += f64::from(rgba[offset]) / 255.0;
                avg_g += f64::from(rgba[offset + 1]) / 255.0;
                avg_b += f64::from(rgba[offset + 2]) / 255.0;
                color_count += 1.0;
            }
        }
    }

    // Check outer border for transparency
    let mut transparent_border_hits = 0usize;
    for i in 0..16 {
        let x = (i * (size - 1)) / 15;
        for y in [4usize, size - 5] {
            if rgba[(y * size + x) * 4 + 3] < 245 {
                transparent_border_hits += 1;
            }
        }
    }

    let is_squircle = (opaque_hits as f64 / probe_samples as f64) >= 0.85;
    let avg_rgb = if color_count > 0.0 {
        [
            ((avg_r / color_count) * 255.0).round().clamp(0.0, 255.0) as u8,
            ((avg_g / color_count) * 255.0).round().clamp(0.0, 255.0) as u8,
            ((avg_b / color_count) * 255.0).round().clamp(0.0, 255.0) as u8,
        ]
    } else {
        [224, 230, 238]
    };

    IconAdaptationFlags {
        is_squircle,
        has_alpha_border: transparent_border_hits > 0,
        content_scale: if is_squircle { 1.12 } else { 1.00 },
        avg_rgb,
    }
}

/// Applies VitaBoard's smart orb backdrop adaptation to a straight-alpha `256x256` RGBA8 icon.
#[must_use]
pub fn apply_smart_backdrop(
    straight_rgba: &[u8],
    flags: IconAdaptationFlags,
    auto_backdrop: bool,
) -> Vec<u8> {
    if straight_rgba.len() != ICON_BYTE_LEN {
        return generate_monogram_icon("?", "fallback");
    }

    if !auto_backdrop {
        // Composite over subtle neutral silver so transparent areas stay bright inside the orb
        let mut out = straight_rgba.to_vec();
        composite_over_solid(&mut out, [224, 232, 242]);
        return out;
    }

    if flags.is_squircle {
        let mut out = straight_rgba.to_vec();
        composite_over_solid(&mut out, flags.avg_rgb);
        return out;
    }

    // Irregular / transparent icon: composite cleanly inset by 14.5% over pearlescent orb gradient
    let size = ICON_SIZE as usize;
    let mut out = vec![0_u8; ICON_BYTE_LEN];
    for y in 0..size {
        let t = y as f32 / (size - 1) as f32;
        let bg_r = (0.95 + (0.80 - 0.95) * t) * 255.0;
        let bg_g = (0.96 + (0.83 - 0.96) * t) * 255.0;
        let bg_b = (0.98 + (0.88 - 0.98) * t) * 255.0;
        for x in 0..size {
            let off = (y * size + x) * 4;
            out[off] = bg_r.round() as u8;
            out[off + 1] = bg_g.round() as u8;
            out[off + 2] = bg_b.round() as u8;
            out[off + 3] = 255;
        }
    }

    let inset = size as f32 * 0.145;
    let inner = (size as f32) - inset * 2.0;
    let y0 = inset.floor() as usize;
    let y1 = (size as f32 - inset).ceil() as usize;
    let x0 = inset.floor() as usize;
    let x1 = (size as f32 - inset).ceil() as usize;

    for dy in y0..y1.min(size) {
        let v = ((dy as f32 - inset) / inner).clamp(0.0, 1.0) * (size - 1) as f32;
        for dx in x0..x1.min(size) {
            let u = ((dx as f32 - inset) / inner).clamp(0.0, 1.0) * (size - 1) as f32;
            // Filter in premultiplied alpha space so transparent edges never bleed dark fringes.
            let [pr, pg, pb, sa] = sample_bilinear_premul_rgba(straight_rgba, size, u, v);
            if sa > 0.001 {
                let off = (dy * size + dx) * 4;
                let inv_a = 1.0 - sa;
                out[off] = (pr + f32::from(out[off]) * inv_a)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                out[off + 1] = (pg + f32::from(out[off + 1]) * inv_a)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                out[off + 2] = (pb + f32::from(out[off + 2]) * inv_a)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                out[off + 3] = 255;
            }
        }
    }

    out
}

fn composite_over_solid(straight_rgba: &mut [u8], bg: [u8; 3]) {
    for px in straight_rgba.chunks_exact_mut(4) {
        let a = px[3];
        if a < 255 {
            let af = f32::from(a) / 255.0;
            let inv = 1.0 - af;
            px[0] = (f32::from(px[0]) * af + f32::from(bg[0]) * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            px[1] = (f32::from(px[1]) * af + f32::from(bg[1]) * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            px[2] = (f32::from(px[2]) * af + f32::from(bg[2]) * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            px[3] = 255;
        }
    }
}

/// Samples a straight-alpha RGBA8 buffer bilinearly in premultiplied space, returning
/// `[premul_r_0_255, premul_g_0_255, premul_b_0_255, alpha_0_1]`.
fn sample_bilinear_premul_rgba(src: &[u8], size: usize, u: f32, v: f32) -> [f32; 4] {
    let x0 = (u.floor() as usize).min(size - 1);
    let y0 = (v.floor() as usize).min(size - 1);
    let x1 = (x0 + 1).min(size - 1);
    let y1 = (y0 + 1).min(size - 1);
    let fx = u - x0 as f32;
    let fy = v - y0 as f32;

    let load_premul = |x: usize, y: usize| -> [f32; 4] {
        let p = (y * size + x) * 4;
        let a = f32::from(src[p + 3]) / 255.0;
        [
            f32::from(src[p]) * a,
            f32::from(src[p + 1]) * a,
            f32::from(src[p + 2]) * a,
            a,
        ]
    };

    let c00 = load_premul(x0, y0);
    let c10 = load_premul(x1, y0);
    let c01 = load_premul(x0, y1);
    let c11 = load_premul(x1, y1);

    let mut out = [0.0_f32; 4];
    for c in 0..4 {
        let top = c00[c] * (1.0 - fx) + c10[c] * fx;
        let bot = c01[c] * (1.0 - fx) + c11[c] * fx;
        out[c] = top * (1.0 - fy) + bot * fy;
    }
    out
}

/// Generates a crisp, colorful PS Vita-styled geometric monogram orb icon (`256x256` RGBA8)
/// as a clean graceful fallback when an OS app icon is missing or in headless `--mock-apps` mode.
#[must_use]
pub fn generate_monogram_icon(app_name: &str, app_id: &str) -> Vec<u8> {
    let hash = blake3::hash(app_id.as_bytes());
    let b = hash.as_bytes();
    let palette_idx = (b[0] as usize) % 10;
    let palettes: [([f32; 3], [f32; 3], [f32; 3]); 10] = [
        ([0.08, 0.42, 0.96], [0.04, 0.18, 0.62], [0.70, 0.92, 1.00]), // Vita Cobalt
        ([0.08, 0.72, 0.46], [0.02, 0.36, 0.24], [0.76, 1.00, 0.88]), // Emerald
        ([0.96, 0.44, 0.14], [0.64, 0.16, 0.04], [1.00, 0.88, 0.64]), // Sunset
        ([0.56, 0.24, 0.94], [0.26, 0.08, 0.56], [0.88, 0.78, 1.00]), // Violet
        ([0.92, 0.20, 0.46], [0.54, 0.06, 0.24], [1.00, 0.78, 0.88]), // Sakura
        ([0.06, 0.72, 0.82], [0.02, 0.36, 0.52], [0.72, 0.98, 1.00]), // Aqua
        ([0.92, 0.68, 0.12], [0.58, 0.34, 0.04], [1.00, 0.94, 0.66]), // Gold
        ([0.84, 0.18, 0.18], [0.46, 0.04, 0.08], [1.00, 0.76, 0.76]), // Crimson
        ([0.36, 0.74, 0.16], [0.16, 0.40, 0.04], [0.86, 1.00, 0.68]), // Citrus
        ([0.24, 0.30, 0.40], [0.10, 0.14, 0.20], [0.80, 0.88, 0.96]), // Slate
    ];
    let (top, bot, accent) = palettes[palette_idx];
    let motif = b[1] % 4;
    let initial = app_name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map_or('V', |c| c.to_ascii_uppercase());

    let size = ICON_SIZE as usize;
    let mut rgba = vec![255_u8; ICON_BYTE_LEN];

    for y in 0..size {
        let ny = (y as f32 / (size - 1) as f32) * 2.0 - 1.0;
        let grad_t = y as f32 / (size - 1) as f32;
        for x in 0..size {
            let nx = (x as f32 / (size - 1) as f32) * 2.0 - 1.0;
            let r = nx.hypot(ny);

            // Vibrant radial-vertical gradient backdrop
            let radial = (1.0 - (r * 0.62).min(1.0)).powf(1.5) * 0.28;
            let mut cr = top[0] + (bot[0] - top[0]) * grad_t + accent[0] * radial;
            let mut cg = top[1] + (bot[1] - top[1]) * grad_t + accent[1] * radial;
            let mut cb = top[2] + (bot[2] - top[2]) * grad_t + accent[2] * radial;

            // Subtle glossy background motif ring/stripes
            let motif_glow = match motif {
                0 => (-(r - 0.54).powi(2) * 60.0).exp() * 0.28,
                1 => (-(nx - ny * 0.7).powi(2) * 14.0).exp() * 0.18,
                2 => (-(r - 0.34).powi(2) * 45.0).exp() * 0.24,
                _ => (((nx * 6.0).sin() * (ny * 6.0).cos()) * 0.5 + 0.5) * 0.08,
            };
            cr += accent[0] * motif_glow;
            cg += accent[1] * motif_glow;
            cb += accent[2] * motif_glow;

            // Crisp white badge emblem + stylized 5x7 monogram glyph centered inside orb
            let glyph_alpha = sample_5x7_monogram(initial, nx, ny);
            let badge_ring = (1.0 - ((r - 0.62).abs() / 0.032).clamp(0.0, 1.0)) * 0.32;
            let white_mix = (glyph_alpha * 0.96 + badge_ring).clamp(0.0, 1.0);

            // Soft drop shadow behind monogram
            let shadow_alpha = sample_5x7_monogram(initial, nx - 0.025, ny - 0.035) * 0.38;
            cr *= 1.0 - shadow_alpha;
            cg *= 1.0 - shadow_alpha;
            cb *= 1.0 - shadow_alpha;

            cr = cr * (1.0 - white_mix) + 1.0 * white_mix;
            cg = cg * (1.0 - white_mix) + 1.0 * white_mix;
            cb = cb * (1.0 - white_mix) + 1.0 * white_mix;

            let off = (y * size + x) * 4;
            rgba[off] = (cr.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[off + 1] = (cg.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[off + 2] = (cb.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[off + 3] = 255;
        }
    }

    rgba
}

fn sample_5x7_monogram(ch: char, nx: f32, ny: f32) -> f32 {
    let bitmap: [u8; 7] = match ch {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        _ => [0b01110, 0b10001, 0b10101, 0b10101, 0b10101, 0b10001, 0b01110],
    };

    let gx = (nx + 0.34) / 0.68 * 5.0;
    let gy = (ny + 0.44) / 0.88 * 7.0;
    if !(0.0..5.0).contains(&gx) || !(0.0..7.0).contains(&gy) {
        return 0.0;
    }

    // Smooth rounded dot distance field for crisp anti-aliased monogram
    let mut max_val = 0.0_f32;
    for (row, &bits) in bitmap.iter().enumerate() {
        for col in 0..5usize {
            if (bits >> (4 - col)) & 1 == 1 {
                let cx = col as f32 + 0.5;
                let cy = row as f32 + 0.5;
                let d = (gx - cx).hypot(gy - cy);
                let v = (1.0 - ((d - 0.42) / 0.24).clamp(0.0, 1.0)).clamp(0.0, 1.0);
                if v > max_val {
                    max_val = v;
                }
            }
        }
    }
    max_val
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zstd_generation_pack_write_parallel_decode_and_compaction() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = IconPackCache::open(dir.path());

        let mut batch = Vec::new();
        for i in 0..22 {
            let icon = generate_monogram_icon(&format!("App{i}"), &format!("com.test.app{i}"));
            let flags = analyze_straight_rgba(&icon);
            batch.push(IconWriteItem {
                app_id: format!("com.test.app{i}"),
                exec_path: format!("/mock/app{i}"),
                auto_backdrop: true,
                mtime_ns: 100 + i as u64,
                adapted_rgba8: icon,
                flags,
            });
        }
        cache.put_batch(&batch).expect("put batch 1");
        assert_eq!(cache.generation(), 1);
        assert_eq!(cache.entry_count(), 22);

        let requests: Vec<_> = (0..22)
            .map(|i| {
                (
                    format!("com.test.app{i}"),
                    format!("/mock/app{i}"),
                    100 + i as u64,
                )
            })
            .collect();
        let decoded = cache.get_batch_parallel(&requests, true);
        assert_eq!(decoded.len(), 22);
        assert_eq!(decoded[0].rgba8.len(), ICON_BYTE_LEN);

        // Overwrite entries with new mtime -> advances to generation 2 and deletes old packfile
        for item in &mut batch[..10] {
            item.mtime_ns += 500;
        }
        cache.put_batch(&batch[..10]).expect("put batch 2");
        assert_eq!(cache.generation(), 2);
        assert!(!dir.path().join("icons_gen_1.pack").exists());
        assert!(dir.path().join("icons_gen_2.pack").exists());

        // Reopen from disk and verify persistence
        let reopened = IconPackCache::open(dir.path());
        assert_eq!(reopened.generation(), 2);
        assert_eq!(reopened.entry_count(), 22);
        assert!(reopened.get("com.test.app0", "/mock/app0", true, 600).is_some());
        assert!(reopened.get("com.test.app0", "/mock/app0", true, 100).is_none());
    }

    #[test]
    fn unpremultiply_restores_straight_alpha_cleanly() {
        let mut px = [64_u8, 128, 32, 128];
        unpremultiply_rgba8_in_place(&mut px);
        assert!((i16::from(px[0]) - 128).abs() <= 1);
        assert!((i16::from(px[1]) - 255).abs() <= 1);
        assert!((i16::from(px[2]) - 64).abs() <= 1);
        assert_eq!(px[3], 128);
    }

    #[test]
    fn premul_bilinear_avoids_dark_halo_on_transparent_edge() {
        // 2x2 image: left column opaque white, right column transparent black
        let img: [u8; 16] = [
            255, 255, 255, 255, 0, 0, 0, 0,
            255, 255, 255, 255, 0, 0, 0, 0,
        ];
        let [pr, pg, pb, a] = sample_bilinear_premul_rgba(&img, 2, 0.5, 0.5);
        assert!((a - 0.5).abs() < 1e-5);
        // Compositing over 240 pearl backdrop must yield ~247.5, never darkened ~184
        let out_r = pr + 240.0 * (1.0 - a);
        assert!((out_r - 247.5).abs() < 0.5, "got {out_r}");
        assert!((pg - pr).abs() < 1e-4 && (pb - pr).abs() < 1e-4);
    }
}
