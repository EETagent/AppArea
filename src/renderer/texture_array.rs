use std::collections::HashMap;

use wgpu::{
    CommandEncoderDescriptor, Device, Extent3d, Origin3d, Queue, TexelCopyBufferLayout,
    TexelCopyTextureInfo, Texture, TextureAspect, TextureDescriptor, TextureDimension,
    TextureFormat, TextureUsages, TextureView, TextureViewDescriptor, TextureViewDimension,
};

use crate::cache::icon_pack::{DecodedIcon, ICON_BYTE_LEN, ICON_SIZE};
use crate::renderer::mipmap::MipmapGenerator;

pub const ICON_MIP_LEVELS: u32 = 9; // 256 -> 128 -> 64 -> 32 -> 16 -> 8 -> 4 -> 2 -> 1

/// Zero-bleed `texture_2d_array<f32>` (`Rgba8UnormSrgb`, 9 mip levels) with LRU slot paging
/// for OS libraries larger than the GPU array layer limit. Layer 0 is a luminous pearlescent placeholder.
pub struct IconTextureArray {
    texture: Texture,
    view: TextureView,
    capacity: u32,
    lru_clock: u64,
    slot_by_app: HashMap<String, u32>,
    slot_owner: Vec<Option<String>>,
    slot_last_used: Vec<u64>,
    next_fresh_slot: u32,
}

impl IconTextureArray {
    #[must_use]
    pub fn new(device: &Device, queue: &Queue, mipgen: &MipmapGenerator, max_layers: u32) -> Self {
        let capacity = max_layers.clamp(2, 1024);
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("AppArea Icon Texture2DArray"),
            size: Extent3d {
                width: ICON_SIZE,
                height: ICON_SIZE,
                depth_or_array_layers: capacity,
            },
            mip_level_count: ICON_MIP_LEVELS,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8UnormSrgb,
            usage: TextureUsages::TEXTURE_BINDING
                | TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::COPY_DST,
            view_formats: &[],
        });

        let view = texture.create_view(&TextureViewDescriptor {
            label: Some("AppArea Icon Texture2DArray View"),
            format: Some(TextureFormat::Rgba8UnormSrgb),
            dimension: Some(TextureViewDimension::D2Array),
            base_mip_level: 0,
            mip_level_count: Some(ICON_MIP_LEVELS),
            base_array_layer: 0,
            array_layer_count: Some(capacity),
            ..Default::default()
        });

        // Pre-populate Layer 0 with a soft pearlescent orb placeholder so uncached apps never flicker
        let placeholder = build_placeholder_orb_rgba8();
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: Origin3d { x: 0, y: 0, z: 0 },
                aspect: TextureAspect::All,
            },
            &placeholder,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ICON_SIZE * 4),
                rows_per_image: Some(ICON_SIZE),
            },
            Extent3d {
                width: ICON_SIZE,
                height: ICON_SIZE,
                depth_or_array_layers: 1,
            },
        );
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("Placeholder Mipmap Encoder"),
        });
        mipgen.encode_generate_mipmaps(device, &mut encoder, &texture, &[0], ICON_MIP_LEVELS);
        queue.submit(Some(encoder.finish()));

        Self {
            texture,
            view,
            capacity,
            lru_clock: 1,
            slot_by_app: HashMap::new(),
            slot_owner: vec![None; capacity as usize],
            slot_last_used: vec![0; capacity as usize],
            next_fresh_slot: 1, // Layer 0 reserved for placeholder
        }
    }

    #[must_use]
    pub fn view(&self) -> &TextureView {
        &self.view
    }

    #[must_use]
    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    #[must_use]
    pub fn has_icon(&self, app_id: &str) -> bool {
        self.slot_by_app.contains_key(app_id)
    }

    /// Looks up an app's texture array layer (updating its LRU timestamp), or returns Layer 0 placeholder.
    pub fn layer_for_app(&mut self, app_id: &str) -> u32 {
        if let Some(&slot) = self.slot_by_app.get(app_id) {
            self.lru_clock += 1;
            self.slot_last_used[slot as usize] = self.lru_clock;
            slot
        } else {
            0
        }
    }

    pub fn clear_all_icons(&mut self) {
        self.slot_by_app.clear();
        self.slot_owner.fill(None);
        self.slot_last_used.fill(0);
        self.next_fresh_slot = 1;
    }

    fn allocate_slot(&mut self, app_id: &str) -> u32 {
        if let Some(&existing) = self.slot_by_app.get(app_id) {
            self.lru_clock += 1;
            self.slot_last_used[existing as usize] = self.lru_clock;
            return existing;
        }

        let slot = if self.next_fresh_slot < self.capacity {
            let s = self.next_fresh_slot;
            self.next_fresh_slot += 1;
            s
        } else {
            // Evict least-recently-used slot (excluding Layer 0 placeholder)
            let mut lru_slot = 1_u32;
            let mut lru_time = u64::MAX;
            for s in 1..self.capacity {
                let t = self.slot_last_used[s as usize];
                if t < lru_time {
                    lru_time = t;
                    lru_slot = s;
                }
            }
            if let Some(evicted) = self.slot_owner[lru_slot as usize].take() {
                self.slot_by_app.remove(&evicted);
            }
            lru_slot
        };

        self.lru_clock += 1;
        self.slot_by_app.insert(app_id.to_owned(), slot);
        self.slot_owner[slot as usize] = Some(app_id.to_owned());
        self.slot_last_used[slot as usize] = self.lru_clock;
        slot
    }

    /// Uploads a batch of decoded `256x256` RGBA8 icons into array layers and generates full
    /// 9-level gamma-correct mipmaps in ONE single `CommandEncoder` submission.
    pub fn upload_batch(
        &mut self,
        device: &Device,
        queue: &Queue,
        mipgen: &MipmapGenerator,
        icons: &[DecodedIcon],
    ) {
        if icons.is_empty() {
            return;
        }

        let mut uploaded_layers = Vec::with_capacity(icons.len());
        for icon in icons {
            if icon.rgba8.len() != ICON_BYTE_LEN {
                continue;
            }
            let layer = self.allocate_slot(&icon.app_id);
            queue.write_texture(
                TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: 0,
                    origin: Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: TextureAspect::All,
                },
                &icon.rgba8,
                TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ICON_SIZE * 4),
                    rows_per_image: Some(ICON_SIZE),
                },
                Extent3d {
                    width: ICON_SIZE,
                    height: ICON_SIZE,
                    depth_or_array_layers: 1,
                },
            );
            if !uploaded_layers.contains(&layer) {
                uploaded_layers.push(layer);
            }
        }

        if !uploaded_layers.is_empty() {
            let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
                label: Some("AppArea Batched Mipmap Encoder"),
            });
            mipgen.encode_generate_mipmaps(
                device,
                &mut encoder,
                &self.texture,
                &uploaded_layers,
                ICON_MIP_LEVELS,
            );
            queue.submit(Some(encoder.finish()));
        }
    }
}

fn build_placeholder_orb_rgba8() -> Vec<u8> {
    let size = ICON_SIZE as usize;
    let mut out = vec![255_u8; ICON_BYTE_LEN];
    for y in 0..size {
        let t = y as f32 / (size - 1) as f32;
        let r = (0.92 + (0.78 - 0.92) * t) * 255.0;
        let g = (0.95 + (0.84 - 0.95) * t) * 255.0;
        let b = (0.99 + (0.92 - 0.99) * t) * 255.0;
        for x in 0..size {
            let off = (y * size + x) * 4;
            out[off] = r as u8;
            out[off + 1] = g as u8;
            out[off + 2] = b as u8;
            out[off + 3] = 255;
        }
    }
    out
}
