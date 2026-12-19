use std::collections::HashMap;
use std::f64::consts::PI;
use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use wgpu::{
    AddressMode, BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout,
    BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingResource, BindingType, BlendState,
    Buffer, BufferBindingType, BufferDescriptor, BufferUsages, ColorTargetState, ColorWrites,
    CommandEncoderDescriptor, CompareFunction, DepthBiasState, DepthStencilState, Device, Extent3d,
    Face, FilterMode, FragmentState, FrontFace, IndexFormat, LoadOp, MipmapFilterMode,
    MultisampleState, Operations, PipelineCache, PipelineCompilationOptions,
    PipelineLayoutDescriptor, PolygonMode, PrimitiveState, PrimitiveTopology, Queue,
    RenderPassColorAttachment, RenderPassDepthStencilAttachment, RenderPassDescriptor,
    RenderPipeline, RenderPipelineDescriptor, SamplerBindingType, SamplerDescriptor,
    ShaderModuleDescriptor,
    ShaderSource, ShaderStages, StencilState, StoreOp, Texture, TextureDescriptor,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView,
    TextureViewDescriptor, TextureViewDimension, VertexState,
};

use crate::cache::icon_pack::DecodedIcon;
use crate::config::i18n::L10n;
use crate::config::settings::VitaSettings;
use crate::config::themes::{ThemeRegistry, WavePalette};
use crate::engine::animation::compute_echo_shells;
use crate::engine::folder::ContextMenuAction;
use crate::engine::layout::{EditChromeMetrics, FolderViewMetrics, Size2, VitaGridMetrics};
use crate::engine::physics::VitaPhysicsEngine;
use crate::renderer::RendererError;
use crate::renderer::context::{DEPTH_FORMAT, MSAA_SAMPLE_COUNT};
use crate::renderer::mesh::BubbleMesh;
use crate::renderer::mipmap::MipmapGenerator;
use crate::renderer::text::{LabelDrawRequest, LabelRenderer};
use crate::renderer::texture_array::IconTextureArray;

const WAVE_WGSL: &str = include_str!("../../assets/shaders/wave.wgsl");
const RIPPLE_WGSL: &str = include_str!("../../assets/shaders/ripple.wgsl");
const SHADOW_WGSL: &str = include_str!("../../assets/shaders/shadow.wgsl");
const BUBBLE_WGSL: &str = include_str!("../../assets/shaders/bubble.wgsl");
const FOLDER_BUBBLE_WGSL: &str = include_str!("../../assets/shaders/folder_bubble.wgsl");
const FOLDER_SPHERE_WGSL: &str = include_str!("../../assets/shaders/folder_sphere.wgsl");
const VITA_CHROME_WGSL: &str = include_str!("../../assets/shaders/vita_chrome.wgsl");
const BURST_WGSL: &str = include_str!("../../assets/shaders/burst.wgsl");
const DOTS_WGSL: &str = include_str!("../../assets/shaders/dots.wgsl");

// ---- 16-Byte Aligned GPU Uniform & Storage Instance Structs ----

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct WaveUniforms {
    pub viewport_size: [f32; 2],
    pub time: f32,
    pub scroll_offset: f32,
    pub bg_alpha: f32,
    pub hue_shift_rad: f32,
    pub saturation: f32,
    pub brightness: f32,
    pub wave_speed: f32,
    pub wave_amplitude: f32,
    pub wave_glow: f32,
    pub scroll_parallax: f32,
    pub gyro_offset: [f32; 2],
    pub motes_intensity: f32,
    pub gyro_strength: f32,
    pub top_color: [f32; 4],
    pub mid_color: [f32; 4],
    pub glow_color: [f32; 4],
    pub bottom_color: [f32; 4],
    pub ribbon_tint: [f32; 4],
    pub target_is_srgb: f32,
    pub _pad: [f32; 3],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct SceneUniforms {
    pub viewport_size: [f32; 2],
    pub gyro_offset: [f32; 2],
    pub gyro_strength: f32,
    pub coin_thickness: f32,
    pub lens_refraction: f32,
    pub specular_intensity: f32,
    pub specular_size: f32,
    pub rim_fresnel_glow: f32,
    pub bottom_bounce_glow: f32,
    pub back_frost_opacity: f32,
    pub icon_crop_zoom: f32,
    pub icon_vibrancy: f32,
    pub target_is_srgb: f32,
    pub _pad0: f32,
    pub theme_tint: [f32; 4],
    pub theme_deep: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct RippleInstance {
    pub rect_px: [f32; 4],
    pub alpha: f32,
    pub progress: f32,
    pub intensity: f32,
    pub _pad0: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct ShadowInstance {
    pub center_px: [f32; 2],
    pub radius_px: f32,
    pub opacity: f32,
    pub softness: f32,
    pub _pad: [f32; 3],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct BubbleInstance {
    pub center_px: [f32; 2],
    pub squash_xy: [f32; 2],
    pub radius_px: f32,
    pub scale: f32,
    pub alpha: f32,
    pub hover_glow: f32,
    pub rot_x: f32,
    pub rot_y: f32,
    pub rot_z: f32,
    pub z_slice_base: f32,
    pub z_slice_width: f32,
    pub is_echo_shell: f32,
    pub focus_ring: f32,
    pub icon_layer: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct FolderBubbleInstance {
    pub center_px: [f32; 2],
    pub squash_xy: [f32; 2],
    pub radius_px: f32,
    pub scale: f32,
    pub alpha: f32,
    pub hover_glow: f32,
    pub rot_x: f32,
    pub rot_y: f32,
    pub rot_z: f32,
    pub z_slice_base: f32,
    pub z_slice_width: f32,
    pub focus_ring: f32,
    pub merge_highlight: f32,
    pub mini_count: u32,
    pub mini_layers_0: [u32; 4],
    pub mini_layers_1: [u32; 4],
    pub mini_layers_2: [u32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct FolderSphereInstance {
    pub center_px: [f32; 2],
    pub radius_px: f32,
    pub progress: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct ChromeInstance {
    pub rect_px: [f32; 4],
    pub params: [f32; 4],
    pub color: [f32; 4],
    pub alpha: f32,
    pub kind: u32,
    pub _pad: [u32; 2],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct DotInstance {
    pub rect_px: [f32; 4],
    pub alpha: f32,
    pub active_weight: f32,
    pub _pad: [f32; 2],
}

/// Persistent pre-allocated CPU staging Vec + grow-only GPU storage buffer (zero per-frame allocations).
struct GrowableStorage<T: Pod> {
    label: &'static str,
    cpu: Vec<T>,
    gpu: Buffer,
    capacity: usize,
    bind_group: BindGroup,
}

impl<T: Pod> GrowableStorage<T> {
    fn new(
        device: &Device,
        layout: &BindGroupLayout,
        scene_buf: &Buffer,
        label: &'static str,
        initial_cap: usize,
    ) -> Self {
        let cap = initial_cap.max(4);
        let gpu = device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size: (cap * std::mem::size_of::<T>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = Self::make_bg(device, layout, scene_buf, &gpu, label);
        Self {
            label,
            cpu: Vec::with_capacity(cap),
            gpu,
            capacity: cap,
            bind_group,
        }
    }

    fn make_bg(
        device: &Device,
        layout: &BindGroupLayout,
        scene_buf: &Buffer,
        storage_buf: &Buffer,
        label: &'static str,
    ) -> BindGroup {
        device.create_bind_group(&BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: scene_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: storage_buf.as_entire_binding(),
                },
            ],
        })
    }

    fn upload(
        &mut self,
        device: &Device,
        queue: &Queue,
        layout: &BindGroupLayout,
        scene_buf: &Buffer,
    ) -> u32 {
        let count = self.cpu.len();
        if count == 0 {
            return 0;
        }
        if count > self.capacity {
            let new_cap = count.next_power_of_two().max(self.capacity * 2);
            self.gpu = device.create_buffer(&BufferDescriptor {
                label: Some(self.label),
                size: (new_cap * std::mem::size_of::<T>()) as u64,
                usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.capacity = new_cap;
            self.bind_group = Self::make_bg(device, layout, scene_buf, &self.gpu, self.label);
        }
        queue.write_buffer(&self.gpu, 0, bytemuck::cast_slice(&self.cpu));
        count as u32
    }
}

struct MsaaTargets {
    width: u32,
    height: u32,
    _msaa_color: Texture,
    msaa_color_view: TextureView,
    _msaa_depth: Texture,
    msaa_depth_view: TextureView,
}

/// Single-RenderPass TBDR 3D GPU Renderer (~7 draw calls per frame).
pub struct LauncherRenderer {
    color_format: TextureFormat,
    bubble_mesh: BubbleMesh,
    mipmap_gen: MipmapGenerator,
    pub icon_array: IconTextureArray,
    labels: LabelRenderer,

    // Pipelines (ALL configured for 4x MSAA + Depth32Float inside the single RenderPass)
    wave_pipeline: RenderPipeline,
    ripple_pipeline: RenderPipeline,
    shadow_pipeline: RenderPipeline,
    bubble_pipeline: RenderPipeline,
    folder_bubble_pipeline: RenderPipeline,
    folder_sphere_pipeline: RenderPipeline,
    chrome_pipeline: RenderPipeline,
    burst_pipeline: RenderPipeline,
    dots_pipeline: RenderPipeline,

    // Persistent uniform & instanced storage buffers
    wave_uniform_buf: Buffer,
    wave_bind_group: BindGroup,
    scene_uniform_buf: Buffer,
    instanced_bgl: BindGroupLayout,
    icon_bind_group: BindGroup,

    ripples: GrowableStorage<RippleInstance>,
    chrome_back: GrowableStorage<ChromeInstance>,
    shadows: GrowableStorage<ShadowInstance>,
    bubbles: GrowableStorage<BubbleInstance>,
    folder_bubbles: GrowableStorage<FolderBubbleInstance>,
    chrome_home_badges: GrowableStorage<ChromeInstance>,
    folder_sphere: GrowableStorage<FolderSphereInstance>,
    chrome_folder_back: GrowableStorage<ChromeInstance>,
    folder_shadows: GrowableStorage<ShadowInstance>,
    folder_members: GrowableStorage<BubbleInstance>,
    bursts: GrowableStorage<BubbleInstance>,
    dots: GrowableStorage<DotInstance>,
    chrome_front: GrowableStorage<ChromeInstance>,
    label_requests: Vec<LabelDrawRequest>,

    msaa_targets: Option<MsaaTargets>,
    active_palette: WavePalette,
    palette_initialized: bool,
}

impl LauncherRenderer {
    #[must_use]
    pub fn new(
        device: &Device,
        queue: &Queue,
        color_format: TextureFormat,
        max_texture_array_layers: u32,
        max_anisotropy: u16,
        cache: Option<&PipelineCache>,
    ) -> Self {
        let bubble_mesh = BubbleMesh::new(device);
        let mipmap_gen = MipmapGenerator::new(device, cache);
        let icon_array = IconTextureArray::new(device, queue, &mipmap_gen, max_texture_array_layers);
        let labels = LabelRenderer::new(device, queue, color_format);

        // Bind group layouts (explicit min_binding_size validates buffer layouts once at creation)
        let wave_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Wave BGL"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: NonZeroU64::new(std::mem::size_of::<WaveUniforms>() as u64),
                },
                count: None,
            }],
        });

        let instanced_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Instanced Scene+Storage BGL"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(
                            std::mem::size_of::<SceneUniforms>() as u64,
                        ),
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let icon_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Icon TextureArray BGL"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let icon_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Icon Trilinear Anisotropic Sampler"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            anisotropy_clamp: max_anisotropy.clamp(1, 16),
            ..Default::default()
        });

        let icon_bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Icon Array BG"),
            layout: &icon_bgl,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(icon_array.view()),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&icon_sampler),
                },
            ],
        });

        let wave_uniform_buf = device.create_buffer(&BufferDescriptor {
            label: Some("Wave Uniforms"),
            size: std::mem::size_of::<WaveUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let wave_bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Wave Uniform BG"),
            layout: &wave_bgl,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: wave_uniform_buf.as_entire_binding(),
            }],
        });

        let scene_uniform_buf = device.create_buffer(&BufferDescriptor {
            label: Some("Scene Uniforms"),
            size: std::mem::size_of::<SceneUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        // Create all 6 pipelines with mandatory 4x MSAA + Depth32Float matching
        let wave_pipeline = make_pipeline(
            device,
            "Wave Pipeline",
            WAVE_WGSL,
            &[&wave_bgl],
            &[],
            color_format,
            None,
            false,
            CompareFunction::Always,
            cache,
        );
        let ripple_pipeline = make_pipeline(
            device,
            "Ripple Pipeline",
            RIPPLE_WGSL,
            &[&instanced_bgl],
            &[],
            color_format,
            None,
            false,
            CompareFunction::Always,
            cache,
        );
        let shadow_pipeline = make_pipeline(
            device,
            "Shadow Pipeline",
            SHADOW_WGSL,
            &[&instanced_bgl],
            &[],
            color_format,
            None,
            false,
            CompareFunction::Always,
            cache,
        );
        let bubble_pipeline = make_pipeline(
            device,
            "Bubble 3D Pipeline",
            BUBBLE_WGSL,
            &[&instanced_bgl, &icon_bgl],
            &[Some(BubbleMesh::vertex_layout())],
            color_format,
            Some(Face::Back),
            true,
            CompareFunction::LessEqual,
            cache,
        );
        let folder_bubble_pipeline = make_pipeline(
            device,
            "Closed Folder 3D Crystal Pipeline",
            FOLDER_BUBBLE_WGSL,
            &[&instanced_bgl, &icon_bgl],
            &[Some(BubbleMesh::vertex_layout())],
            color_format,
            Some(Face::Back),
            false,
            CompareFunction::LessEqual,
            cache,
        );
        let folder_sphere_pipeline = make_pipeline(
            device,
            "Opened Folder Giant Crystal Sphere Pipeline",
            FOLDER_SPHERE_WGSL,
            &[&instanced_bgl],
            &[],
            color_format,
            None,
            false,
            CompareFunction::Always,
            cache,
        );
        let chrome_pipeline = make_pipeline(
            device,
            "PS Vita SDF Chrome Pipeline",
            VITA_CHROME_WGSL,
            &[&instanced_bgl],
            &[],
            color_format,
            None,
            false,
            CompareFunction::Always,
            cache,
        );
        let burst_pipeline = make_pipeline(
            device,
            "Burst 15-Shell Pipeline",
            BURST_WGSL,
            &[&instanced_bgl, &icon_bgl],
            &[Some(BubbleMesh::vertex_layout())],
            color_format,
            Some(Face::Back),
            true,
            CompareFunction::LessEqual,
            cache,
        );
        let dots_pipeline = make_pipeline(
            device,
            "Page Dots Pipeline",
            DOTS_WGSL,
            &[&instanced_bgl],
            &[],
            color_format,
            None,
            false,
            CompareFunction::Always,
            cache,
        );

        let ripples = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Ripple Instances", 16);
        let chrome_back = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Chrome Back Instances", 16);
        let shadows = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Shadow Instances", 64);
        let bubbles = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Bubble Instances", 64);
        let folder_bubbles = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Folder Bubble Instances", 32);
        let chrome_home_badges = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Chrome Home Badges", 64);
        let folder_sphere = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Folder Sphere Instance", 4);
        let chrome_folder_back = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Chrome Folder Back", 8);
        let folder_shadows = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Folder Member Shadows", 16);
        let folder_members = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Folder Member Bubbles", 16);
        let bursts = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Burst Instances", 16);
        let dots = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Dot Instances", 16);
        let chrome_front = GrowableStorage::new(device, &instanced_bgl, &scene_uniform_buf, "Chrome Front Instances", 32);

        Self {
            color_format,
            bubble_mesh,
            mipmap_gen,
            icon_array,
            labels,
            wave_pipeline,
            ripple_pipeline,
            shadow_pipeline,
            bubble_pipeline,
            folder_bubble_pipeline,
            folder_sphere_pipeline,
            chrome_pipeline,
            burst_pipeline,
            dots_pipeline,
            wave_uniform_buf,
            wave_bind_group,
            scene_uniform_buf,
            instanced_bgl,
            icon_bind_group,
            ripples,
            chrome_back,
            shadows,
            bubbles,
            folder_bubbles,
            chrome_home_badges,
            folder_sphere,
            chrome_folder_back,
            folder_shadows,
            folder_members,
            bursts,
            dots,
            chrome_front,
            label_requests: Vec::with_capacity(64),
            msaa_targets: None,
            active_palette: WavePalette::classic_blue(),
            palette_initialized: false,
        }
    }

    pub fn upload_icons(&mut self, device: &Device, queue: &Queue, icons: &[DecodedIcon]) {
        self.icon_array
            .upload_batch(device, queue, &self.mipmap_gen, icons);
    }

    pub fn snap_theme_palette(&mut self, palette: WavePalette) {
        self.active_palette = palette;
        self.palette_initialized = true;
    }

    fn ensure_msaa_targets(&mut self, device: &Device, width: u32, height: u32) -> &MsaaTargets {
        let w = width.max(1);
        let h = height.max(1);
        if self
            .msaa_targets
            .as_ref()
            .is_some_and(|t| t.width != w || t.height != h)
        {
            self.msaa_targets = None;
        }
        let color_format = self.color_format;
        self.msaa_targets.get_or_insert_with(|| {
            let msaa_color = device.create_texture(&TextureDescriptor {
                label: Some("AppArea 4x MSAA Color"),
                size: Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: MSAA_SAMPLE_COUNT,
                dimension: TextureDimension::D2,
                format: color_format,
                usage: TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let msaa_color_view = msaa_color.create_view(&TextureViewDescriptor::default());

            let msaa_depth = device.create_texture(&TextureDescriptor {
                label: Some("AppArea 4x MSAA Depth32Float"),
                size: Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: MSAA_SAMPLE_COUNT,
                dimension: TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let msaa_depth_view = msaa_depth.create_view(&TextureViewDescriptor::default());

            MsaaTargets {
                width: w,
                height: h,
                _msaa_color: msaa_color,
                msaa_color_view,
                _msaa_depth: msaa_depth,
                msaa_depth_view,
            }
        })
    }

    /// Executes an explicit transparent clear pass (`rgba(0,0,0,0)`) so hiding the overlay
    /// never leaves a stale frame or flash in the compositor swapchain.
    pub fn render_transparent_clear(
        &mut self,
        device: &Device,
        queue: &Queue,
        resolve_view: &TextureView,
        width_px: u32,
        height_px: u32,
    ) {
        let targets = self.ensure_msaa_targets(device, width_px, height_px);
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("AppArea Transparent Clear Encoder"),
        });
        {
            let _pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("AppArea Transparent Clear Pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &targets.msaa_color_view,
                    depth_slice: None,
                    resolve_target: Some(resolve_view),
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: &targets.msaa_depth_view,
                    depth_ops: Some(Operations {
                        load: LoadOp::Clear(1.0),
                        store: StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }
        queue.submit(Some(encoder.finish()));
    }

    /// Renders the complete 7-layer LiveArea frame inside ONE single `wgpu::RenderPass`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_frame(
        &mut self,
        device: &Device,
        queue: &Queue,
        resolve_view: &TextureView,
        width_px: u32,
        height_px: u32,
        scale_factor: f64,
        dt: f64,
        physics: &VitaPhysicsEngine,
        settings: &VitaSettings,
        themes: &ThemeRegistry,
    ) -> Result<(), RendererError> {
        let scale = scale_factor.max(1.0);
        let vp_pts = Size2::new(f64::from(width_px) / scale, f64::from(height_px) / scale);
        let vp_f32 = [vp_pts.width as f32, vp_pts.height as f32];
        let metrics = VitaGridMetrics::new(vp_pts, settings);

        // Smooth frame-rate-invariant live color interpolation between silk wave themes
        let target_palette = themes.palette_for(&settings.wave_theme_id);
        if self.palette_initialized {
            let blend = (1.0 - (-dt.max(0.0) * 7.5).exp()).clamp(0.0, 1.0) as f32;
            self.active_palette = self.active_palette.lerp(&target_palette, blend);
        } else {
            self.active_palette = target_palette;
            self.palette_initialized = true;
        }
        let palette = self.active_palette;
        let target_is_srgb = if self.color_format.is_srgb() { 1.0 } else { 0.0 };

        let extra_page_hue = if settings.per_page_hue_shift {
            physics.scroll_offset * 28.0
        } else {
            0.0
        };
        let total_hue_rad = ((settings.hue_shift + extra_page_hue) * PI / 180.0) as f32;

        // 1. Update WaveUniforms & SceneUniforms
        let wave_u = WaveUniforms {
            viewport_size: vp_f32,
            time: physics.elapsed_time as f32,
            scroll_offset: physics.scroll_offset as f32,
            bg_alpha: physics.background_alpha,
            hue_shift_rad: total_hue_rad,
            saturation: settings.wave_saturation as f32,
            brightness: settings.wave_brightness as f32,
            wave_speed: settings.wave_speed as f32,
            wave_amplitude: settings.wave_amplitude as f32,
            wave_glow: settings.wave_glow_intensity as f32,
            scroll_parallax: settings.wave_scroll_parallax as f32,
            gyro_offset: physics.gyro_offset,
            motes_intensity: settings.floating_motes_intensity as f32,
            gyro_strength: settings.gyro_parallax_strength as f32,
            top_color: [palette.top_color[0], palette.top_color[1], palette.top_color[2], 1.0],
            mid_color: [palette.mid_color[0], palette.mid_color[1], palette.mid_color[2], 1.0],
            glow_color: [palette.glow_color[0], palette.glow_color[1], palette.glow_color[2], 1.0],
            bottom_color: [palette.bottom_color[0], palette.bottom_color[1], palette.bottom_color[2], 1.0],
            ribbon_tint: [palette.ribbon_tint[0], palette.ribbon_tint[1], palette.ribbon_tint[2], 1.0],
            target_is_srgb,
            _pad: [0.0; 3],
        };
        queue.write_buffer(&self.wave_uniform_buf, 0, bytemuck::bytes_of(&wave_u));

        let theme_tint = [
            palette.glow_color[0] * 0.55 + palette.mid_color[0] * 0.45,
            palette.glow_color[1] * 0.55 + palette.mid_color[1] * 0.45,
            palette.glow_color[2] * 0.55 + palette.mid_color[2] * 0.45,
            1.0,
        ];
        let theme_deep = [
            palette.top_color[0],
            palette.top_color[1],
            palette.top_color[2],
            1.0,
        ];

        let scene_u = SceneUniforms {
            viewport_size: vp_f32,
            gyro_offset: physics.gyro_offset,
            gyro_strength: settings.gyro_parallax_strength as f32,
            coin_thickness: settings.coin_thickness as f32,
            lens_refraction: settings.lens_refraction as f32,
            specular_intensity: settings.specular_intensity as f32,
            specular_size: settings.specular_size as f32,
            rim_fresnel_glow: settings.rim_fresnel_glow as f32,
            bottom_bounce_glow: settings.bottom_bounce_glow as f32,
            back_frost_opacity: settings.back_frost_opacity as f32,
            icon_crop_zoom: settings.icon_crop_zoom as f32,
            icon_vibrancy: settings.icon_vibrancy as f32,
            target_is_srgb,
            _pad0: 0.0,
            theme_tint,
            theme_deep,
        };
        queue.write_buffer(&self.scene_uniform_buf, 0, bytemuck::bytes_of(&scene_u));

        // 2. Populate persistent CPU staging Vecs (zero per-frame heap allocations after warm-up)
        self.ripples.cpu.clear();
        self.chrome_back.cpu.clear();
        self.shadows.cpu.clear();
        self.bubbles.cpu.clear();
        self.folder_bubbles.cpu.clear();
        self.chrome_home_badges.cpu.clear();
        self.folder_sphere.cpu.clear();
        self.chrome_folder_back.cpu.clear();
        self.folder_shadows.cpu.clear();
        self.folder_members.cpu.clear();
        self.bursts.cpu.clear();
        self.dots.cpu.clear();
        self.chrome_front.cpu.clear();
        self.label_requests.clear();

        if physics.background_alpha > 0.01 {
            for ripple in physics.active_ripples() {
                let eased_p = 1.0 - (1.0 - ripple.progress).powf(2.4);
                let r = ripple.start_radius + (ripple.end_radius - ripple.start_radius) * f64::from(eased_p);
                let d = r * 2.0;
                self.ripples.cpu.push(RippleInstance {
                    rect_px: [
                        (ripple.center.x - r) as f32,
                        (ripple.center.y - r) as f32,
                        d as f32,
                        d as f32,
                    ],
                    alpha: physics.background_alpha,
                    progress: ripple.progress,
                    intensity: ripple.intensity,
                    _pad0: 0.0,
                });
            }
        }

        let snapshot = physics.build_frame_render_state(vp_pts, settings);
        let chrome_metrics = EditChromeMetrics::new(vp_pts, &metrics);
        let fm = FolderViewMetrics::new(vp_pts, settings);
        let l10n = L10n::new(settings.language);
        let open_p = snapshot
            .open_folder
            .as_ref()
            .map_or(0.0_f32, |of| of.progress);
        let home_chrome_a = snapshot.edit_mode_alpha * (1.0 - open_p * 1.8).clamp(0.0, 1.0);

        // Background Edit Mode Chrome: translucent home page glass border frame(s) + wallpaper & '+' buttons
        if home_chrome_a > 0.01 {
            // Render active page frame plus next page peeking smoothly at bottom (exact PS Vita Screenshot 3!)
            let total_frames = metrics.page_count(physics.items.len()) + 1;
            let frame_pitch = chrome_metrics.edit_page_pitch();
            for p in 0..total_frames {
                let page_delta = p as f64 - physics.scroll_offset;
                if page_delta.abs() > 1.35 {
                    continue;
                }
                let frame_y = chrome_metrics.page_frame.y + page_delta * frame_pitch;
                let is_trailing_peek = p >= metrics.page_count(physics.items.len());
                let frame_alpha = home_chrome_a
                    * (1.0 - page_delta.abs() as f32 * 0.30).clamp(0.32, 1.0)
                    * if is_trailing_peek { 0.68 } else { 1.0 };
                self.chrome_back.cpu.push(ChromeInstance {
                    rect_px: [
                        chrome_metrics.page_frame.x as f32,
                        frame_y as f32,
                        chrome_metrics.page_frame.width as f32,
                        chrome_metrics.page_frame.height as f32,
                    ],
                    params: [chrome_metrics.page_frame_radius as f32, 0.0, 0.0, 0.0],
                    color: [0.0; 4],
                    alpha: frame_alpha,
                    kind: 2,
                    _pad: [0; 2],
                });
            }

            // Wallpaper/Theme settings mini-icon inside bottom-right of active page frame
            let tb = chrome_metrics.theme_btn_rect;
            self.chrome_back.cpu.push(ChromeInstance {
                rect_px: [tb.x as f32, tb.y as f32, tb.width as f32, tb.height as f32],
                params: [
                    6.0,
                    if snapshot.theme_btn_hovered { 1.0 } else { 0.0 },
                    0.0,
                    0.0,
                ],
                color: [0.0; 4],
                alpha: home_chrome_a,
                kind: 5,
                _pad: [0; 2],
            });

            // White glossy '+' quick new-folder tab with leftward pointer beak outside bottom-right of frame
            let nf_r = chrome_metrics.new_folder_btn_radius / 0.74;
            let nf_c = chrome_metrics.new_folder_btn_center;
            let quad_h = nf_r * 2.0;
            let quad_w = quad_h * 1.48;
            // Shader shifts circle center right by (aspect - 1.0) * 0.42 * half_h -> align circle onto `nf_c`
            let shift_x = (1.48 - 1.0) * 0.42 * nf_r;
            self.chrome_back.cpu.push(ChromeInstance {
                rect_px: [
                    (nf_c.x - quad_w * 0.5 - shift_x) as f32,
                    (nf_c.y - nf_r) as f32,
                    quad_w as f32,
                    quad_h as f32,
                ],
                params: [
                    0.0,
                    if snapshot.new_folder_btn_hovered {
                        1.0
                    } else {
                        0.0
                    },
                    0.0,
                    0.0,
                ],
                color: [0.0; 4],
                alpha: home_chrome_a,
                kind: 6,
                _pad: [0; 2],
            });
        }

        // Drag-to-stack crystal folder forming halo behind target app
        if let Some((mc, mr, ma)) = snapshot.merge_preview {
            self.chrome_back.cpu.push(ChromeInstance {
                rect_px: [
                    (mc.x - mr) as f32,
                    (mc.y - mr) as f32,
                    (mr * 2.0) as f32,
                    (mr * 2.0) as f32,
                ],
                params: [0.0; 4],
                color: [0.0; 4],
                alpha: ma * physics.background_alpha,
                kind: 7,
                _pad: [0; 2],
            });
        }

        let gyro_shadow_x = f64::from(physics.gyro_offset[0]) * 7.5 * settings.gyro_parallax_strength;
        let gyro_shadow_y = f64::from(physics.gyro_offset[1]) * 5.0 * settings.gyro_parallax_strength;

        // Home Grid Shadows (apps + closed folders)
        if settings.shadow_opacity > 0.005 {
            for st in &snapshot.home_app_bubbles {
                let eff_op = (settings.shadow_opacity as f32)
                    * st.alpha
                    * st.shadow_boost.clamp(0.0, 1.35);
                if eff_op <= 0.005 || st.zoom_blur_amount >= 0.35 {
                    continue;
                }
                let y_off = settings.shadow_offset_y
                    * f64::from(st.scale)
                    * (0.65 + 0.35 * f64::from(st.shadow_boost));
                let sh_r = st.radius
                    * f64::from(st.scale)
                    * settings.shadow_scale
                    * (0.88 + 0.14 * f64::from(st.shadow_boost));
                self.shadows.cpu.push(ShadowInstance {
                    center_px: [
                        (st.screen_center.x + gyro_shadow_x) as f32,
                        (st.screen_center.y + y_off + gyro_shadow_y) as f32,
                    ],
                    radius_px: sh_r as f32,
                    opacity: eff_op * (1.0 - st.zoom_blur_amount * 2.5).max(0.0),
                    softness: (settings.shadow_softness as f32) * (0.85 + 0.15 * st.shadow_boost),
                    _pad: [0.0; 3],
                });
            }
            for fst in &snapshot.home_folder_bubbles {
                let eff_op = (settings.shadow_opacity as f32)
                    * fst.alpha
                    * fst.shadow_boost.clamp(0.0, 1.35)
                    * 0.85;
                if eff_op <= 0.005 {
                    continue;
                }
                let y_off = settings.shadow_offset_y
                    * f64::from(fst.scale)
                    * (0.65 + 0.35 * f64::from(fst.shadow_boost));
                let sh_r = fst.radius
                    * f64::from(fst.scale)
                    * settings.shadow_scale
                    * (0.88 + 0.14 * f64::from(fst.shadow_boost));
                self.shadows.cpu.push(ShadowInstance {
                    center_px: [
                        (fst.screen_center.x + gyro_shadow_x) as f32,
                        (fst.screen_center.y + y_off + gyro_shadow_y) as f32,
                    ],
                    radius_px: sh_r as f32,
                    opacity: eff_op,
                    softness: (settings.shadow_softness as f32) * (0.85 + 0.15 * fst.shadow_boost),
                    _pad: [0.0; 3],
                });
            }
        }

        // Home Grid 3D App Bubbles + 15-Shell Zoom-Blur Burst (Z-range [0.48, 0.90])
        let home_names: HashMap<&str, &str> = snapshot
            .home_app_names
            .iter()
            .map(|(id, name)| (id.as_str(), name.as_str()))
            .collect();
        let total_home = (snapshot.home_app_bubbles.len() + snapshot.home_folder_bubbles.len()).max(1);
        let home_slice_span = 0.42_f32 / total_home as f32;

        for (draw_idx, st) in snapshot.home_app_bubbles.iter().enumerate() {
            if st.alpha <= 0.001 {
                continue;
            }
            let icon_layer = self.icon_array.layer_for_app(&st.app_id);
            let z_base = 0.90 - (draw_idx + 1) as f32 * home_slice_span;
            let z_width = home_slice_span * 0.82;

            if st.zoom_blur_amount > 0.02 {
                push_burst_shells(&mut self.bursts.cpu, st, icon_layer);
            } else {
                self.bubbles.cpu.push(BubbleInstance {
                    center_px: [st.screen_center.x as f32, st.screen_center.y as f32],
                    squash_xy: [st.squash_x, st.squash_y],
                    radius_px: st.radius as f32,
                    scale: st.scale,
                    alpha: st.alpha,
                    hover_glow: st.hover_glow,
                    rot_x: st.rot_x,
                    rot_y: st.rot_y,
                    rot_z: st.rot_z,
                    z_slice_base: z_base,
                    z_slice_width: z_width,
                    is_echo_shell: 0.0,
                    focus_ring: if st.is_focused { 1.0 } else { 0.0 },
                    icon_layer,
                });
            }

            // Home grid Edit Mode white circular '...' badge on app bubble
            if home_chrome_a > 0.01 && !st.is_launching {
                let (bc, br) = EditChromeMetrics::ellipsis_badge_for_bubble(
                    st.screen_center,
                    st.radius * f64::from(st.scale),
                );
                let pad_r = br / 0.72;
                let hov = snapshot.hovered_ellipsis_id.as_deref() == Some(st.app_id.as_str());
                self.chrome_home_badges.cpu.push(ChromeInstance {
                    rect_px: [
                        (bc.x - pad_r) as f32,
                        (bc.y - pad_r) as f32,
                        (pad_r * 2.0) as f32,
                        (pad_r * 2.0) as f32,
                    ],
                    params: [0.0, if hov { 1.0 } else { 0.0 }, 0.0, 0.0],
                    color: [0.0; 4],
                    alpha: home_chrome_a * st.alpha,
                    kind: 3,
                    _pad: [0; 2],
                });
            }

            if settings.show_labels
                && st.label_alpha > 0.01
                && let Some(&name) = home_names.get(st.app_id.as_str())
            {
                let max_label_w_pts = (metrics.col_pitch * 0.92).max(110.0);
                let label_top_pts = st.screen_center.y
                    + st.radius * f64::from(st.scale * st.squash_y)
                    + metrics.label_gap;
                self.label_requests.push(LabelDrawRequest {
                    app_id: st.app_id.clone(),
                    text: name.to_owned(),
                    center_x_px: (st.screen_center.x * scale) as f32,
                    top_y_px: (label_top_pts * scale) as f32,
                    max_width_px: (max_label_w_pts * scale) as f32,
                    font_size_px: (metrics.label_font_size * scale) as f32,
                    alpha: st.label_alpha,
                    shadow_strength: settings.label_shadow_strength as f32,
                    scale_factor: scale as f32,
                    color: [255, 255, 255],
                    bold: false,
                });
            }
        }

        // Home Grid Closed 3D Translucent Crystal Folder Bubbles (with live 3-4-3 mini icons!)
        let folder_z_offset = snapshot.home_app_bubbles.len();
        for (f_idx, fst) in snapshot.home_folder_bubbles.iter().enumerate() {
            if fst.alpha <= 0.001 {
                continue;
            }
            let z_base = 0.90 - (folder_z_offset + f_idx + 1) as f32 * home_slice_span;
            let z_width = home_slice_span * 0.82;

            let mut layers = [0_u32; 12];
            let mini_count = fst.mini_app_ids.len().min(10);
            for (i, app_id) in fst.mini_app_ids.iter().take(10).enumerate() {
                layers[i] = self.icon_array.layer_for_app(app_id);
            }

            self.folder_bubbles.cpu.push(FolderBubbleInstance {
                center_px: [fst.screen_center.x as f32, fst.screen_center.y as f32],
                squash_xy: [fst.squash_x, fst.squash_y],
                radius_px: fst.radius as f32,
                scale: fst.scale,
                alpha: fst.alpha,
                hover_glow: fst.hover_glow,
                rot_x: fst.rot_x,
                rot_y: fst.rot_y,
                rot_z: fst.rot_z,
                z_slice_base: z_base,
                z_slice_width: z_width,
                focus_ring: if fst.is_focused { 1.0 } else { 0.0 },
                merge_highlight: fst.merge_highlight,
                mini_count: mini_count as u32,
                mini_layers_0: [layers[0], layers[1], layers[2], layers[3]],
                mini_layers_1: [layers[4], layers[5], layers[6], layers[7]],
                mini_layers_2: [layers[8], layers[9], 0, 0],
            });

            if home_chrome_a > 0.01 {
                let (bc, br) = EditChromeMetrics::ellipsis_badge_for_bubble(
                    fst.screen_center,
                    fst.radius * f64::from(fst.scale),
                );
                let pad_r = br / 0.72;
                let hov = snapshot.hovered_ellipsis_id.as_deref() == Some(fst.folder_id.as_str());
                self.chrome_home_badges.cpu.push(ChromeInstance {
                    rect_px: [
                        (bc.x - pad_r) as f32,
                        (bc.y - pad_r) as f32,
                        (pad_r * 2.0) as f32,
                        (pad_r * 2.0) as f32,
                    ],
                    params: [0.0, if hov { 1.0 } else { 0.0 }, 0.0, 0.0],
                    color: [0.0; 4],
                    alpha: home_chrome_a * fst.alpha,
                    kind: 3,
                    _pad: [0; 2],
                });
            }

            if settings.show_labels && fst.label_alpha > 0.01 {
                let max_label_w_pts = (metrics.col_pitch * 0.92).max(110.0);
                let label_top_pts = fst.screen_center.y
                    + fst.radius * f64::from(fst.scale * fst.squash_y)
                    + metrics.label_gap;
                self.label_requests.push(LabelDrawRequest {
                    app_id: fst.folder_id.clone(),
                    text: fst.name.clone(),
                    center_x_px: (fst.screen_center.x * scale) as f32,
                    top_y_px: (label_top_pts * scale) as f32,
                    max_width_px: (max_label_w_pts * scale) as f32,
                    font_size_px: (metrics.label_font_size * scale) as f32,
                    alpha: fst.label_alpha,
                    shadow_strength: settings.label_shadow_strength as f32,
                    scale_factor: scale as f32,
                    color: [255, 255, 255],
                    bold: false,
                });
            }
        }

        // Left-Edge Page Indicator Dots (fade smoothly out while inside an opened folder)
        let total_pages = metrics.page_count(physics.items.len());
        let dots_alpha = physics.ui_chrome_alpha * (1.0 - open_p * 2.2).clamp(0.0, 1.0);
        if total_pages > 1 && dots_alpha > 0.01 {
            let quad_size = metrics.dot_radius * 6.2;
            for p in 0..total_pages {
                let center = metrics.dot_center(p, total_pages);
                let dist = (physics.scroll_offset as f32 - p as f32).abs();
                let active_weight = (1.0 - dist).max(0.0);
                self.dots.cpu.push(DotInstance {
                    rect_px: [
                        (center.x - quad_size * 0.5) as f32,
                        (center.y - quad_size * 0.5) as f32,
                        quad_size as f32,
                        quad_size as f32,
                    ],
                    alpha: dots_alpha,
                    active_weight,
                    _pad: [0.0; 2],
                });
            }
        }

        // Opened Folder Giant Translucent Crystal Sphere, Title Pill, & 3-4-3 Member Orbs (Z-range [0.045, 0.44])
        if let Some(ref of) = snapshot.open_folder {
            if of.progress > 0.002 {
                self.folder_sphere.cpu.push(FolderSphereInstance {
                    center_px: [of.sphere_center.x as f32, of.sphere_center.y as f32],
                    radius_px: of.sphere_radius as f32,
                    progress: of.progress,
                });

                // Glossy dark translucent title bar pill ("Favorites" in Screenshot 2!)
                let pill_a = ((of.progress - 0.18) / 0.82).clamp(0.0, 1.0);
                if pill_a > 0.01 {
                    let pill = of.title_pill;
                    let pill_corner = (pill.height * 0.22).clamp(8.0, 14.0);
                    self.chrome_folder_back.cpu.push(ChromeInstance {
                        rect_px: [
                            pill.x as f32,
                            pill.y as f32,
                            pill.width as f32,
                            pill.height as f32,
                        ],
                        params: [
                            pill_corner as f32,
                            if of.title_hovered { 1.0 } else { 0.0 },
                            if of.is_editing_title { 1.0 } else { 0.0 },
                            0.0,
                        ],
                        color: [0.0; 4],
                        alpha: pill_a,
                        kind: 0,
                        _pad: [0; 2],
                    });

                    let title_font_px = (of.title_font_size * scale) as f32;
                    let title_line_h_pts = of.title_font_size * 1.24;
                    let title_top_pts = pill.y + (pill.height - title_line_h_pts) * 0.5;
                    let title_center_x_pts = pill.x + pill.width * 0.5;

                    if !of.title_display.is_empty() {
                        self.label_requests.push(LabelDrawRequest {
                            app_id: format!("__folder_title_{}", of.folder_id),
                            text: of.title_display.clone(),
                            center_x_px: (title_center_x_pts * scale) as f32,
                            top_y_px: (title_top_pts * scale) as f32,
                            max_width_px: ((pill.width - 28.0).max(80.0) * scale) as f32,
                            font_size_px: title_font_px,
                            alpha: pill_a,
                            shadow_strength: 0.75,
                            scale_factor: scale as f32,
                            color: [255, 255, 255],
                            bold: true,
                        });
                    }

                    // Exact inline text caret measured directly via cosmic-text
                    if of.caret_visible {
                        let (full_w_px, pref_w_px) = self.labels.measure_prefix_width(
                            &of.title_display,
                            of.caret_char_idx,
                            title_font_px,
                            true,
                        );
                        let full_w_pts = f64::from(full_w_px) / scale;
                        let pref_w_pts = f64::from(pref_w_px) / scale;
                        let caret_x = title_center_x_pts - full_w_pts * 0.5 + pref_w_pts;
                        let caret_h = of.title_font_size * 1.15;
                        let caret_y = pill.y + (pill.height - caret_h) * 0.5;
                        self.chrome_folder_back.cpu.push(ChromeInstance {
                            rect_px: [caret_x as f32, caret_y as f32, 2.2, caret_h as f32],
                            params: [0.0; 4],
                            color: [0.0; 4],
                            alpha: pill_a,
                            kind: 1,
                            _pad: [0; 2],
                        });
                    }
                }
            }

            let member_names: HashMap<&str, &str> = of
                .member_names
                .iter()
                .map(|(id, name)| (id.as_str(), name.as_str()))
                .collect();

            // Folder member shadows
            if settings.shadow_opacity > 0.005 {
                for st in &of.members {
                    let eff_op = (settings.shadow_opacity as f32)
                        * st.alpha
                        * st.shadow_boost.clamp(0.0, 1.35)
                        * 0.88;
                    if eff_op <= 0.005 || st.zoom_blur_amount >= 0.35 {
                        continue;
                    }
                    let y_off = settings.shadow_offset_y
                        * f64::from(st.scale)
                        * (0.65 + 0.35 * f64::from(st.shadow_boost));
                    let sh_r = st.radius
                        * f64::from(st.scale)
                        * settings.shadow_scale
                        * (0.88 + 0.14 * f64::from(st.shadow_boost));
                    self.folder_shadows.cpu.push(ShadowInstance {
                        center_px: [
                            (st.screen_center.x + gyro_shadow_x) as f32,
                            (st.screen_center.y + y_off + gyro_shadow_y) as f32,
                        ],
                        radius_px: sh_r as f32,
                        opacity: eff_op * (1.0 - st.zoom_blur_amount * 2.5).max(0.0),
                        softness: (settings.shadow_softness as f32)
                            * (0.85 + 0.15 * st.shadow_boost),
                        _pad: [0.0; 3],
                    });
                }
            }

            // Folder 3-4-3 member 3D orbs + Edit Mode '...' badges + member labels
            let total_members = of.members.len().max(1);
            let member_slice_span = 0.39_f32 / total_members as f32;
            let folder_edit_a = snapshot.edit_mode_alpha * ((of.progress - 0.25) / 0.75).clamp(0.0, 1.0);

            for (draw_idx, st) in of.members.iter().enumerate() {
                if st.alpha <= 0.001 {
                    continue;
                }
                let icon_layer = self.icon_array.layer_for_app(&st.app_id);
                let z_base = 0.44 - (draw_idx + 1) as f32 * member_slice_span;
                let z_width = member_slice_span * 0.82;

                if st.zoom_blur_amount > 0.02 {
                    push_burst_shells(&mut self.bursts.cpu, st, icon_layer);
                } else {
                    self.folder_members.cpu.push(BubbleInstance {
                        center_px: [st.screen_center.x as f32, st.screen_center.y as f32],
                        squash_xy: [st.squash_x, st.squash_y],
                        radius_px: st.radius as f32,
                        scale: st.scale,
                        alpha: st.alpha,
                        hover_glow: st.hover_glow,
                        rot_x: st.rot_x,
                        rot_y: st.rot_y,
                        rot_z: st.rot_z,
                        z_slice_base: z_base,
                        z_slice_width: z_width,
                        is_echo_shell: 0.0,
                        focus_ring: if st.is_focused { 1.0 } else { 0.0 },
                        icon_layer,
                    });
                }

                if folder_edit_a > 0.01 && !st.is_launching {
                    let (bc, br) = EditChromeMetrics::ellipsis_badge_for_bubble(
                        st.screen_center,
                        st.radius * f64::from(st.scale),
                    );
                    let pad_r = br / 0.72;
                    let hov = snapshot.hovered_ellipsis_id.as_deref() == Some(st.app_id.as_str());
                    self.chrome_front.cpu.push(ChromeInstance {
                        rect_px: [
                            (bc.x - pad_r) as f32,
                            (bc.y - pad_r) as f32,
                            (pad_r * 2.0) as f32,
                            (pad_r * 2.0) as f32,
                        ],
                        params: [0.0, if hov { 1.0 } else { 0.0 }, 0.0, 0.0],
                        color: [0.0; 4],
                        alpha: folder_edit_a * st.alpha,
                        kind: 3,
                        _pad: [0; 2],
                    });
                }

                if settings.show_labels
                    && st.label_alpha > 0.01
                    && let Some(&name) = member_names.get(st.app_id.as_str())
                {
                    let max_label_w_pts = (fm.col_pitch * 0.90).max(105.0);
                    let label_top_pts = st.screen_center.y
                        + st.radius * f64::from(st.scale * st.squash_y)
                        + fm.label_gap;
                    self.label_requests.push(LabelDrawRequest {
                        app_id: format!("__folder_mem_{}", st.app_id),
                        text: name.to_owned(),
                        center_x_px: (st.screen_center.x * scale) as f32,
                        top_y_px: (label_top_pts * scale) as f32,
                        max_width_px: (max_label_w_pts * scale) as f32,
                        font_size_px: (fm.label_font_size * scale) as f32,
                        alpha: st.label_alpha,
                        shadow_strength: settings.label_shadow_strength as f32,
                        scale_factor: scale as f32,
                        color: [255, 255, 255],
                        bold: false,
                    });
                }
            }
        }

        // Bottom-Left PS Vita Glossy Dark Charcoal Circular Back Button (Screenshots 2 & 3!)
        if snapshot.back_button_alpha > 0.01 {
            let bc = chrome_metrics.back_btn_center;
            let br = chrome_metrics.back_btn_radius / 0.92;
            self.chrome_front.cpu.push(ChromeInstance {
                rect_px: [
                    (bc.x - br) as f32,
                    (bc.y - br) as f32,
                    (br * 2.0) as f32,
                    (br * 2.0) as f32,
                ],
                params: [
                    0.0,
                    if snapshot.back_btn_hovered { 1.0 } else { 0.0 },
                    0.0,
                    0.0,
                ],
                color: [0.0; 4],
                alpha: snapshot.back_button_alpha,
                kind: 4,
                _pad: [0; 2],
            });
        }

        // PS Vita Frosted '...' Action Context Menu Popup
        if let Some(ref menu) = snapshot.context_menu {
            let (card, row_h) = EditChromeMetrics::popup_menu_rect(
                menu.anchor_badge,
                menu.actions.len(),
                vp_pts,
            );
            // Suppress underlying bubble labels occluded by the opaque frosted popup card
            let card_left_px = ((card.x - 4.0) * scale) as f32;
            let card_right_px = ((card.x + card.width + 4.0) * scale) as f32;
            let card_top_px = ((card.y - 4.0) * scale) as f32;
            let card_bot_px = ((card.y + card.height + 4.0) * scale) as f32;
            self.label_requests.retain(|req| {
                let est_half_w = (req.text.chars().count() as f32 * req.font_size_px * 0.34)
                    .min(req.max_width_px * 0.5)
                    .max(req.font_size_px);
                let l = req.center_x_px - est_half_w;
                let r = req.center_x_px + est_half_w;
                let t = req.top_y_px;
                let b = req.top_y_px + req.font_size_px * 1.45;
                r < card_left_px || l > card_right_px || b < card_top_px || t > card_bot_px
            });

            let pad = 12.0;
            self.chrome_front.cpu.push(ChromeInstance {
                rect_px: [
                    (card.x - pad) as f32,
                    (card.y - pad) as f32,
                    (card.width + pad * 2.0) as f32,
                    (card.height + pad * 2.0) as f32,
                ],
                params: [11.0, 0.0, 0.0, 0.0],
                color: [0.0; 4],
                alpha: 1.0,
                kind: 8,
                _pad: [0; 2],
            });

            let menu_font_pts = (row_h * 0.42).clamp(13.5, 17.5);
            for (row_idx, &action) in menu.actions.iter().enumerate() {
                let row_y = card.y + 8.0 + row_idx as f64 * row_h;
                let is_hov = menu.hovered_row == Some(row_idx);
                if is_hov {
                    self.chrome_front.cpu.push(ChromeInstance {
                        rect_px: [
                            (card.x + 6.0) as f32,
                            (row_y + 2.0) as f32,
                            (card.width - 12.0) as f32,
                            (row_h - 4.0) as f32,
                        ],
                        params: [7.0, 1.0, 0.0, 0.0],
                        color: [0.0; 4],
                        alpha: 1.0,
                        kind: 9,
                        _pad: [0; 2],
                    });
                }

                let action_text = match action {
                    ContextMenuAction::CreateFolder => l10n.action_create_folder(),
                    ContextMenuAction::OpenFolder => l10n.action_open_folder(),
                    ContextMenuAction::RenameFolder => l10n.action_rename_folder(),
                    ContextMenuAction::DeleteFolder => l10n.action_delete_folder(),
                    ContextMenuAction::RemoveFromFolder => l10n.action_remove_from_folder(),
                    ContextMenuAction::LaunchApp => l10n.action_launch_app(),
                };
                let text_top_pts = row_y + (row_h - menu_font_pts * 1.24) * 0.5;
                self.label_requests.push(LabelDrawRequest {
                    app_id: format!("__ctx_row_{row_idx}_{action:?}"),
                    text: action_text.to_owned(),
                    center_x_px: ((card.x + card.width * 0.5) * scale) as f32,
                    top_y_px: (text_top_pts * scale) as f32,
                    max_width_px: ((card.width - 20.0) * scale) as f32,
                    font_size_px: (menu_font_pts * scale) as f32,
                    alpha: 1.0,
                    shadow_strength: if is_hov { 0.35 } else { 0.0 },
                    scale_factor: scale as f32,
                    color: if is_hov {
                        [255, 255, 255]
                    } else {
                        [26, 36, 54]
                    },
                    bold: true,
                });
            }
        }

        // Upload grow-only storage buffers
        let num_ripples =
            self.ripples
                .upload(device, queue, &self.instanced_bgl, &self.scene_uniform_buf);
        let num_chrome_back =
            self.chrome_back
                .upload(device, queue, &self.instanced_bgl, &self.scene_uniform_buf);
        let num_shadows =
            self.shadows
                .upload(device, queue, &self.instanced_bgl, &self.scene_uniform_buf);
        let num_bubbles =
            self.bubbles
                .upload(device, queue, &self.instanced_bgl, &self.scene_uniform_buf);
        let num_folder_bubbles =
            self.folder_bubbles
                .upload(device, queue, &self.instanced_bgl, &self.scene_uniform_buf);
        let num_home_badges = self.chrome_home_badges.upload(
            device,
            queue,
            &self.instanced_bgl,
            &self.scene_uniform_buf,
        );
        let num_folder_sphere = self.folder_sphere.upload(
            device,
            queue,
            &self.instanced_bgl,
            &self.scene_uniform_buf,
        );
        let num_chrome_folder_back = self.chrome_folder_back.upload(
            device,
            queue,
            &self.instanced_bgl,
            &self.scene_uniform_buf,
        );
        let num_folder_shadows = self.folder_shadows.upload(
            device,
            queue,
            &self.instanced_bgl,
            &self.scene_uniform_buf,
        );
        let num_folder_members = self.folder_members.upload(
            device,
            queue,
            &self.instanced_bgl,
            &self.scene_uniform_buf,
        );
        let num_bursts =
            self.bursts
                .upload(device, queue, &self.instanced_bgl, &self.scene_uniform_buf);
        let num_dots =
            self.dots
                .upload(device, queue, &self.instanced_bgl, &self.scene_uniform_buf);
        let num_chrome_front =
            self.chrome_front
                .upload(device, queue, &self.instanced_bgl, &self.scene_uniform_buf);

        // Prepare glyphon batched text pass
        self.labels
            .prepare(device, queue, width_px, height_px, &self.label_requests)?;

        // Ensure 4x MSAA color + Depth32Float targets match physical pixel size
        let targets = self.ensure_msaa_targets(device, width_px, height_px);
        let msaa_color_view = &targets.msaa_color_view;
        let msaa_depth_view = &targets.msaa_depth_view;

        // 3. Execute ALL LiveArea draw passes inside ONE single TBDR wgpu::RenderPass!
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("AppArea Frame Encoder"),
        });
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("AppArea Single-Pass TBDR LiveArea"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: msaa_color_view,
                    depth_slice: None,
                    resolve_target: Some(resolve_view),
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: msaa_depth_view,
                    depth_ops: Some(Operations {
                        load: LoadOp::Clear(1.0),
                        store: StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            // Draw 1: Silk Wave Backdrop & Bokeh Motes
            if physics.background_alpha > 0.001 {
                pass.set_pipeline(&self.wave_pipeline);
                pass.set_bind_group(0, &self.wave_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }

            // Draw 2: Interactive Water Ripples
            if num_ripples > 0 {
                pass.set_pipeline(&self.ripple_pipeline);
                pass.set_bind_group(0, &self.ripples.bind_group, &[]);
                pass.draw(0..6, 0..num_ripples);
            }

            // Draw 3: Edit Mode Home Page Frame, Wallpaper & '+' Controls, and Merge Preview Halo
            if num_chrome_back > 0 {
                pass.set_pipeline(&self.chrome_pipeline);
                pass.set_bind_group(0, &self.chrome_back.bind_group, &[]);
                pass.draw(0..6, 0..num_chrome_back);
            }

            // Draw 4: Home Grid Analytical Soft Drop Shadows
            if num_shadows > 0 {
                pass.set_pipeline(&self.shadow_pipeline);
                pass.set_bind_group(0, &self.shadows.bind_group, &[]);
                pass.draw(0..6, 0..num_shadows);
            }

            // Draw 5: Home Grid True 3D Lenticular Glass App Orbs
            if num_bubbles > 0 {
                pass.set_pipeline(&self.bubble_pipeline);
                pass.set_bind_group(0, &self.bubbles.bind_group, &[]);
                pass.set_bind_group(1, &self.icon_bind_group, &[]);
                pass.set_vertex_buffer(0, self.bubble_mesh.vertex_buffer.slice(..));
                pass.set_index_buffer(self.bubble_mesh.index_buffer.slice(..), IndexFormat::Uint32);
                pass.draw_indexed(0..self.bubble_mesh.index_count, 0, 0..num_bubbles);
            }

            // Draw 6: Home Grid Closed 3D Translucent Crystal Folder Orbs (with live 3-4-3 mini icons!)
            if num_folder_bubbles > 0 {
                pass.set_pipeline(&self.folder_bubble_pipeline);
                pass.set_bind_group(0, &self.folder_bubbles.bind_group, &[]);
                pass.set_bind_group(1, &self.icon_bind_group, &[]);
                pass.set_vertex_buffer(0, self.bubble_mesh.vertex_buffer.slice(..));
                pass.set_index_buffer(self.bubble_mesh.index_buffer.slice(..), IndexFormat::Uint32);
                pass.draw_indexed(0..self.bubble_mesh.index_count, 0, 0..num_folder_bubbles);
            }

            // Draw 7: Left-Edge Glowing Page Indicator Dots
            if num_dots > 0 {
                pass.set_pipeline(&self.dots_pipeline);
                pass.set_bind_group(0, &self.dots.bind_group, &[]);
                pass.draw(0..6, 0..num_dots);
            }

            // Draw 8: Home Grid Edit Mode '...' White Circular Action Badges
            if num_home_badges > 0 {
                pass.set_pipeline(&self.chrome_pipeline);
                pass.set_bind_group(0, &self.chrome_home_badges.bind_group, &[]);
                pass.draw(0..6, 0..num_home_badges);
            }

            // Draw 9: Opened Folder Giant Translucent Crystal Sphere Backdrop
            if num_folder_sphere > 0 {
                pass.set_pipeline(&self.folder_sphere_pipeline);
                pass.set_bind_group(0, &self.folder_sphere.bind_group, &[]);
                pass.draw(0..3, 0..1);
            }

            // Draw 10: Opened Folder Glossy Dark Title Pill & Inline Caret
            if num_chrome_folder_back > 0 {
                pass.set_pipeline(&self.chrome_pipeline);
                pass.set_bind_group(0, &self.chrome_folder_back.bind_group, &[]);
                pass.draw(0..6, 0..num_chrome_folder_back);
            }

            // Draw 11: Opened Folder 3-4-3 Member Drop Shadows
            if num_folder_shadows > 0 {
                pass.set_pipeline(&self.shadow_pipeline);
                pass.set_bind_group(0, &self.folder_shadows.bind_group, &[]);
                pass.draw(0..6, 0..num_folder_shadows);
            }

            // Draw 12: Opened Folder 3-4-3 Member 3D Lenticular Glass Orbs
            if num_folder_members > 0 {
                pass.set_pipeline(&self.bubble_pipeline);
                pass.set_bind_group(0, &self.folder_members.bind_group, &[]);
                pass.set_bind_group(1, &self.icon_bind_group, &[]);
                pass.set_vertex_buffer(0, self.bubble_mesh.vertex_buffer.slice(..));
                pass.set_index_buffer(self.bubble_mesh.index_buffer.slice(..), IndexFormat::Uint32);
                pass.draw_indexed(0..self.bubble_mesh.index_count, 0, 0..num_folder_members);
            }

            // Draw 13: 15-Shell Radial Zoom-Blur Launch Burst
            if num_bursts > 0 {
                pass.set_pipeline(&self.burst_pipeline);
                pass.set_bind_group(0, &self.bursts.bind_group, &[]);
                pass.set_bind_group(1, &self.icon_bind_group, &[]);
                pass.set_vertex_buffer(0, self.bubble_mesh.vertex_buffer.slice(..));
                pass.set_index_buffer(self.bubble_mesh.index_buffer.slice(..), IndexFormat::Uint32);
                pass.draw_indexed(0..self.bubble_mesh.index_count, 0, 0..num_bursts);
            }

            // Draw 14: Foreground PS Vita Chrome (Folder '...' Badges, Bottom-Left Back Button, Popup Card)
            if num_chrome_front > 0 {
                pass.set_pipeline(&self.chrome_pipeline);
                pass.set_bind_group(0, &self.chrome_front.bind_group, &[]);
                pass.draw(0..6, 0..num_chrome_front);
            }

            // Draw 15: Crisp Multi-Script Retina Labels, Folder Title, and Popup Menu Text
            if !self.label_requests.is_empty() {
                self.labels.render(&mut pass)?;
            }
        }

        queue.submit(Some(encoder.finish()));
        if !self.label_requests.is_empty() {
            self.labels.trim_atlas();
        }
        Ok(())
    }
}

fn push_burst_shells(
    bursts: &mut Vec<BubbleInstance>,
    st: &crate::engine::physics::BubbleRenderState,
    icon_layer: u32,
) {
    let shells = compute_echo_shells(st.scale, st.alpha, st.zoom_blur_amount);
    let burst_span = 0.034_f32 / shells.len() as f32;
    let burst_z_width = burst_span * 0.82;
    for (shell_idx, sh) in shells.into_iter().enumerate() {
        if sh.alpha <= 0.001 {
            continue;
        }
        let shell_z_base = 0.038 - (shell_idx + 1) as f32 * burst_span;
        bursts.push(BubbleInstance {
            center_px: [st.screen_center.x as f32, st.screen_center.y as f32],
            squash_xy: [st.squash_x, st.squash_y],
            radius_px: st.radius as f32,
            scale: sh.scale,
            alpha: sh.alpha,
            hover_glow: st.hover_glow,
            rot_x: st.rot_x,
            rot_y: st.rot_y,
            rot_z: st.rot_z,
            z_slice_base: shell_z_base,
            z_slice_width: burst_z_width,
            is_echo_shell: 1.0,
            focus_ring: 0.0,
            icon_layer,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn make_pipeline(
    device: &Device,
    label: &str,
    wgsl_source: &str,
    bind_group_layouts: &[&BindGroupLayout],
    vertex_buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
    color_format: TextureFormat,
    cull_mode: Option<Face>,
    depth_write_enabled: bool,
    depth_compare: CompareFunction,
    cache: Option<&PipelineCache>,
) -> RenderPipeline {
    let shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some(label),
        source: ShaderSource::Wgsl(wgsl_source.into()),
    });
    let opt_layouts: Vec<Option<&BindGroupLayout>> = bind_group_layouts.iter().copied().map(Some).collect();
    let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &opt_layouts,
        immediate_size: 0,
    });

    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: PipelineCompilationOptions::default(),
            buffers: vertex_buffers,
        },
        fragment: Some(FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: PipelineCompilationOptions::default(),
            targets: &[Some(ColorTargetState {
                format: color_format,
                blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: ColorWrites::ALL,
            })],
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleList,
            strip_index_format: None,
            front_face: FrontFace::Ccw,
            cull_mode,
            unclipped_depth: false,
            polygon_mode: PolygonMode::Fill,
            conservative: false,
        },
        // Mandatory depth_stencil matching for our single 4x MSAA + Depth32Float RenderPass
        depth_stencil: Some(DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(depth_write_enabled),
            depth_compare: Some(depth_compare),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        }),
        multisample: MultisampleState {
            count: MSAA_SAMPLE_COUNT,
            mask: !0,
            alpha_to_coverage_enabled: false,
        },
        multiview_mask: None,
        cache,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_structs_are_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<WaveUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<SceneUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<RippleInstance>() % 16, 0);
        assert_eq!(std::mem::size_of::<ShadowInstance>() % 16, 0);
        assert_eq!(std::mem::size_of::<BubbleInstance>() % 16, 0);
        assert_eq!(std::mem::size_of::<FolderBubbleInstance>() % 16, 0);
        assert_eq!(std::mem::size_of::<FolderSphereInstance>() % 16, 0);
        assert_eq!(std::mem::size_of::<ChromeInstance>() % 16, 0);
        assert_eq!(std::mem::size_of::<DotInstance>() % 16, 0);
    }
}
