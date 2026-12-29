use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use wgpu::{
    Adapter, CompositeAlphaMode, Device, DeviceDescriptor, Features, Instance, InstanceDescriptor,
    Limits, PipelineCache, PipelineCacheDescriptor, PowerPreference, PresentMode, Queue,
    RequestAdapterOptions, Surface, SurfaceCapabilities, SurfaceColorSpace, SurfaceColorSpaces,
    SurfaceConfiguration, TextureFormat, TextureUsages,
};

use crate::config::atomic_write_bytes;
use crate::renderer::RendererError;

pub const MSAA_SAMPLE_COUNT: u32 = 4;
pub const DEPTH_FORMAT: TextureFormat = TextureFormat::Depth32Float;

fn surface_format(
    caps: &SurfaceCapabilities,
    prefer_srgb: bool,
    can_reinterpret: bool,
) -> Result<(TextureFormat, SurfaceColorSpace), RendererError> {
    // Display P3 uses the sRGB transfer curve. Keep linear blending and MSAA resolves
    // by selecting a format that performs the encoding in hardware.
    if prefer_srgb {
        let p3 = caps
            .format_capabilities
            .iter()
            .filter(|pair| pair.color_spaces.contains(SurfaceColorSpaces::DISPLAY_P3))
            .map(|pair| pair.format)
            .filter(|f| f.is_srgb() || (can_reinterpret && f.add_srgb_suffix().is_srgb()))
            .min_by_key(|f| !f.is_srgb());
        if let Some(format) = p3 {
            return Ok((format, SurfaceColorSpace::DisplayP3));
        }
    }
    let format = caps
        .formats
        .iter()
        .find(|f| f.is_srgb() == prefer_srgb)
        .or_else(|| caps.formats.first())
        .ok_or(RendererError::NoSurfaceFormat)?;
    Ok((*format, SurfaceColorSpace::Auto))
}

// The launcher and glyphon pipelines must match both attachments of the same pass.
pub(super) const LAUNCHER_MSAA: wgpu::MultisampleState = wgpu::MultisampleState {
    count: MSAA_SAMPLE_COUNT,
    mask: !0,
    alpha_to_coverage_enabled: false,
};

pub(super) fn launcher_depth(
    write: bool,
    compare: wgpu::CompareFunction,
) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: Some(write),
        depth_compare: Some(compare),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    }
}

/// Shared `Arc<wgpu::Device>` and `Arc<wgpu::Queue>` used across both the fullscreen Launcher
/// surface and the on-demand zero-dependency Settings window surface.
pub struct GpuContext {
    pub instance: Instance,
    pub adapter: Adapter,
    pub device: Arc<Device>,
    pub queue: Arc<Queue>,
    pub pipeline_cache: Option<PipelineCache>,
    pipeline_cache_path: Option<PathBuf>,
    pub max_texture_array_layers: u32,
    pub max_anisotropy: u16,
    pub is_software_fallback: bool,
}

impl GpuContext {
    /// Initializes a GPU context suitable for a live window surface (sharing `Device`/`Queue`
    /// with both Launcher and Settings windows).
    pub fn new_for_surface(
        instance: Instance,
        compatible_surface: Option<&Surface<'_>>,
        pipeline_cache_path: Option<PathBuf>,
    ) -> Result<Self, RendererError> {
        pollster::block_on(Self::init_async(
            instance,
            compatible_surface,
            pipeline_cache_path,
        ))
    }

    /// Initializes a headless GPU context with automatic software fallback adapter for CI.
    pub fn new_headless(pipeline_cache_path: Option<PathBuf>) -> Result<Self, RendererError> {
        let instance = Instance::new(InstanceDescriptor::new_without_display_handle());
        pollster::block_on(Self::init_async(instance, None, pipeline_cache_path))
    }

    async fn init_async(
        instance: Instance,
        compatible_surface: Option<&Surface<'_>>,
        pipeline_cache_path: Option<PathBuf>,
    ) -> Result<Self, RendererError> {
        let (adapter, is_software_fallback) = if let Ok(a) = instance
            .request_adapter(&RequestAdapterOptions {
                power_preference: PowerPreference::HighPerformance,
                compatible_surface,
                force_fallback_adapter: false,
                ..Default::default()
            })
            .await
        {
            (a, false)
        } else {
            let fallback = instance
                .request_adapter(&RequestAdapterOptions {
                    power_preference: PowerPreference::LowPower,
                    compatible_surface,
                    force_fallback_adapter: true,
                    ..Default::default()
                })
                .await
                .map_err(|_| RendererError::NoAdapter)?;
            (fallback, true)
        };

        let adapter_limits = adapter.limits();
        let adapter_features = adapter.features();

        let mut required_features = Features::empty();
        let has_pipeline_cache = adapter_features.contains(Features::PIPELINE_CACHE);
        if has_pipeline_cache {
            required_features |= Features::PIPELINE_CACHE;
        }

        let desired_layers = adapter_limits.max_texture_array_layers.clamp(2, 1024);
        let mut required_limits =
            Limits::downlevel_defaults().using_resolution(adapter_limits.clone());
        required_limits.max_texture_array_layers = desired_layers;
        required_limits.max_storage_buffers_per_shader_stage = adapter_limits
            .max_storage_buffers_per_shader_stage
            .clamp(1, 4);
        required_limits.max_buffer_size = adapter_limits.max_buffer_size.min(256 * 1024 * 1024);

        let (device, queue) = adapter
            .request_device(&DeviceDescriptor {
                label: Some("AppArea GPU Device"),
                required_features,
                required_limits,
                ..Default::default()
            })
            .await?;

        let pipeline_cache = if has_pipeline_cache {
            let cached_bytes = pipeline_cache_path
                .as_deref()
                .and_then(|p| fs::read(p).ok());
            // SAFETY: `wgpu::Device::create_pipeline_cache` validates driver/device headers when
            // `fallback: true` is set, discarding incompatible or corrupted blobs safely.
            let cache = unsafe {
                device.create_pipeline_cache(&PipelineCacheDescriptor {
                    label: Some("AppArea Pipeline Cache"),
                    data: cached_bytes.as_deref(),
                    fallback: true,
                })
            };
            Some(cache)
        } else {
            None
        };

        Ok(Self {
            instance,
            adapter,
            device: Arc::new(device),
            queue: Arc::new(queue),
            pipeline_cache,
            pipeline_cache_path,
            max_texture_array_layers: desired_layers,
            max_anisotropy: 8,
            is_software_fallback,
        })
    }

    /// Snapshots the GPU pipeline cache bytes (if supported) so the caller can persist them
    /// off the main event/render thread.
    #[must_use]
    pub fn pipeline_cache_snapshot(&self) -> Option<(PathBuf, Vec<u8>)> {
        let cache = self.pipeline_cache.as_ref()?;
        let path = self.pipeline_cache_path.as_ref()?;
        let bytes = cache.get_data()?;
        Some((path.clone(), bytes))
    }

    /// Persists the GPU pipeline cache atomically on supported backends (Vulkan/DX12).
    pub fn persist_pipeline_cache(&self) {
        if let Some((path, bytes)) = self.pipeline_cache_snapshot() {
            let _ = atomic_write_bytes(&path, &bytes);
        }
    }

    /// Configures a window surface with premultiplied transparency (graceful fallback),
    /// tear-free AutoVsync/Fifo pacing, and `desired_maximum_frame_latency = 1`.
    pub fn configure_surface(
        &self,
        surface: &Surface<'_>,
        width: u32,
        height: u32,
        prefer_transparent: bool,
        prefer_srgb: bool,
    ) -> Result<SurfaceConfiguration, RendererError> {
        let caps = surface.get_capabilities(&self.adapter);
        let flags = self.adapter.get_downlevel_capabilities().flags;
        let (format, color_space) = surface_format(
            &caps,
            prefer_srgb,
            flags.contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS),
        )?;

        let present_mode = if caps.present_modes.contains(&PresentMode::AutoVsync) {
            PresentMode::AutoVsync
        } else {
            PresentMode::Fifo
        };

        let alpha_mode = if prefer_transparent {
            if caps
                .alpha_modes
                .contains(&CompositeAlphaMode::PreMultiplied)
            {
                CompositeAlphaMode::PreMultiplied
            } else if caps
                .alpha_modes
                .contains(&CompositeAlphaMode::PostMultiplied)
            {
                CompositeAlphaMode::PostMultiplied
            } else if caps.alpha_modes.contains(&CompositeAlphaMode::Auto) {
                CompositeAlphaMode::Auto
            } else {
                caps.alpha_modes
                    .first()
                    .copied()
                    .unwrap_or(CompositeAlphaMode::Opaque)
            }
        } else {
            caps.alpha_modes
                .iter()
                .copied()
                .find(|m| *m == CompositeAlphaMode::Opaque)
                .or_else(|| caps.alpha_modes.first().copied())
                .unwrap_or(CompositeAlphaMode::Opaque)
        };

        let config = SurfaceConfiguration {
            usage: TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode,
            alpha_mode,
            view_formats: if color_space == SurfaceColorSpace::DisplayP3 && !format.is_srgb() {
                vec![format.add_srgb_suffix()]
            } else {
                vec![]
            },
            desired_maximum_frame_latency: 1,
            color_space,
        };
        surface.configure(&self.device, &config);
        Ok(config)
    }

    #[must_use]
    pub fn cache_path(&self) -> Option<&Path> {
        self.pipeline_cache_path.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::SurfaceFormatCapabilities;

    #[test]
    fn display_p3_requires_a_compatible_format_pair() {
        let mut caps = SurfaceCapabilities::default();
        assert!(surface_format(&caps, true, true).is_err());
        let srgb = TextureFormat::Bgra8UnormSrgb;
        caps.formats = vec![TextureFormat::Bgra8Unorm, srgb];
        caps.format_capabilities.push(SurfaceFormatCapabilities {
            format: TextureFormat::Rgba16Float,
            color_spaces: SurfaceColorSpaces::DISPLAY_P3,
        });
        assert_eq!(
            surface_format(&caps, true, true).unwrap(),
            (srgb, SurfaceColorSpace::Auto)
        );
        caps.format_capabilities.push(SurfaceFormatCapabilities {
            format: TextureFormat::Bgra8Unorm,
            color_spaces: SurfaceColorSpaces::DISPLAY_P3,
        });
        assert_eq!(
            surface_format(&caps, true, false).unwrap(),
            (srgb, SurfaceColorSpace::Auto)
        );
        assert_eq!(
            surface_format(&caps, true, true).unwrap(),
            (TextureFormat::Bgra8Unorm, SurfaceColorSpace::DisplayP3)
        );
        // Explicit-only format pairs need not appear in caps.formats.
        let p3 = TextureFormat::Rgba8UnormSrgb;
        caps.format_capabilities.push(SurfaceFormatCapabilities {
            format: p3,
            color_spaces: SurfaceColorSpaces::DISPLAY_P3,
        });
        assert_eq!(
            surface_format(&caps, true, true).unwrap(),
            (p3, SurfaceColorSpace::DisplayP3)
        );
    }
}
