use std::collections::HashMap;
use std::sync::Arc;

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
    slots: HashMap<Arc<str>, IconSlot>,
}

struct IconSlot {
    layer: u32,
    last_used: u64,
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
        write_layer(queue, &texture, 0, &build_placeholder_orb_rgba8());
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
            slots: HashMap::new(),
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
        self.slots.contains_key(app_id)
    }

    /// Looks up an app's texture array layer (updating its LRU timestamp), or returns Layer 0 placeholder.
    pub fn layer_for_app(&mut self, app_id: &str) -> u32 {
        let Some(slot) = self.slots.get_mut(app_id) else {
            return 0;
        };
        self.lru_clock += 1;
        slot.last_used = self.lru_clock;
        slot.layer
    }

    pub fn clear_all_icons(&mut self) {
        self.slots.clear();
        self.lru_clock = 0;
    }

    fn allocate_slot(&mut self, app_id: &str) -> u32 {
        let existing = self.layer_for_app(app_id);
        if existing != 0 {
            return existing;
        }

        // Layers are dense from 1. Once full, a new icon reuses the oldest layer.
        let mut layer = self.slots.len() as u32 + 1;
        if layer == self.capacity
            && let Some((id, oldest)) = self.slots.iter().min_by_key(|(_, slot)| slot.last_used)
        {
            layer = oldest.layer;
            let evicted = Arc::clone(id);
            self.slots.remove(&evicted);
        }

        self.lru_clock += 1;
        self.slots.insert(
            Arc::from(app_id),
            IconSlot {
                layer,
                last_used: self.lru_clock,
            },
        );
        layer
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
            write_layer(queue, &self.texture, layer, &icon.rgba8);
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

fn write_layer(queue: &Queue, texture: &Texture, layer: u32, rgba: &[u8]) {
    queue.write_texture(
        TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: Origin3d {
                x: 0,
                y: 0,
                z: layer,
            },
            aspect: TextureAspect::All,
        },
        rgba,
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
}

fn build_placeholder_orb_rgba8() -> Vec<u8> {
    let size = ICON_SIZE as usize;
    let mut out = vec![255_u8; ICON_BYTE_LEN];
    for y in 0..size {
        let t = y as f32 / (size - 1) as f32;
        let r = (0.92 + (0.78 - 0.92) * t) * 255.0;
        let g = (0.95 + (0.84 - 0.95) * t) * 255.0;
        let b = (0.99 + (0.92 - 0.99) * t) * 255.0;
        let row = &mut out[y * size * 4..(y + 1) * size * 4];
        for pixel in row.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[r as u8, g as u8, b as u8, 255]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer::context::GpuContext;

    #[test]
    fn icon_eviction_preserves_recent_layers_and_reserves_zero() {
        let gpu = GpuContext::new_headless(None).expect("headless GPU");
        let mipmaps = MipmapGenerator::new(&gpu.device, None);
        let mut icons = IconTextureArray::new(&gpu.device, &gpu.queue, &mipmaps, 3);
        assert_eq!(icons.allocate_slot("a"), 1);
        assert_eq!(icons.allocate_slot("b"), 2);
        assert_eq!(icons.layer_for_app("a"), 1);
        assert_eq!(icons.allocate_slot("c"), 2);
        assert!(!icons.has_icon("b"));
        assert_eq!(icons.layer_for_app("b"), 0);
        assert_eq!(icons.allocate_slot("a"), 1);
        icons.clear_all_icons();
        assert_eq!(icons.layer_for_app("c"), 0);
        assert_eq!(icons.allocate_slot("d"), 1);
    }
}
