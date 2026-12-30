mod frame;

use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use wgpu::{
    AddressMode, BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout,
    BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingResource, BindingType, BlendState,
    Buffer, BufferBindingType, BufferDescriptor, BufferUsages, ColorTargetState, ColorWrites,
    CommandEncoderDescriptor, CompareFunction, Device, Extent3d, Face, FilterMode, FragmentState,
    IndexFormat, LoadOp, MipmapFilterMode, Operations, PipelineCache, PipelineCompilationOptions,
    PipelineLayoutDescriptor, PrimitiveState, Queue, RenderPassColorAttachment,
    RenderPassDepthStencilAttachment, RenderPassDescriptor, RenderPipeline,
    RenderPipelineDescriptor, SamplerBindingType, SamplerDescriptor, ShaderModuleDescriptor,
    ShaderSource, ShaderStages, StoreOp, TextureDescriptor, TextureDimension, TextureSampleType,
    TextureUsages, TextureView, TextureViewDescriptor, TextureViewDimension, VertexState,
};

use crate::cache::icon_pack::DecodedIcon;
use crate::config::settings::VitaSettings;
use crate::config::themes::{ThemeRegistry, WavePalette};
use crate::engine::layout::Size2;
use crate::engine::physics::VitaPhysicsEngine;
use crate::renderer::context::{DEPTH_FORMAT, LAUNCHER_MSAA, MSAA_SAMPLE_COUNT, launcher_depth};
use crate::renderer::mesh::BubbleMesh;
use crate::renderer::mipmap::MipmapGenerator;
use crate::renderer::text::LabelRenderer;
use crate::renderer::texture_array::IconTextureArray;
use crate::renderer::{ColorTarget, RendererError};

// A vertical strip shares each crest sample across the full viewport height.
const WAVE_SEGMENTS: u32 = 128;
const WAVE_VERTICES: u32 = 2 * (WAVE_SEGMENTS + 1);

// Every launcher shader shares the output transfer function.
macro_rules! launcher_shader {
    ($($file:literal),+) => {
        concat!(include_str!("../../assets/shaders/color.wgsl"),
            $(include_str!(concat!("../../assets/shaders/", $file, ".wgsl")),)+)
    };
}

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
    pub _pad: [f32; 2],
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
pub struct CoinTransform {
    pub center_px: [f32; 2],
    pub squash_xy: [f32; 2],
    pub radius_px: f32,
    pub scale: f32,
    pub alpha: f32,
    pub hover_glow: f32,
    pub rot_xy: [f32; 2],
    pub z_slice_base: f32,
    pub z_slice_width: f32,
    pub focus_ring: f32,
    pub rotation: [f32; 9],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct BubbleInstance {
    pub transform: CoinTransform,
    pub _pad: u32,
    pub icon_layer: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct FolderBubbleInstance {
    pub transform: CoinTransform,
    pub merge_highlight: f32,
    pub mini_count: u32,
    pub mini_layers: [u32; 12],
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

// Geometry determines both the pipeline layout and its draw command.
#[derive(Clone, Copy)]
enum Geometry {
    Wave,
    Quad,
    FolderSphere,
    Bubble,
    Folder,
    Burst,
}

struct Pipeline {
    raw: RenderPipeline,
    geometry: Geometry,
}

struct ScenePass<'a, 'encoder> {
    pass: wgpu::RenderPass<'encoder>,
    queue: &'a Queue,
    storage: StorageFactory<'a>,
    icons: &'a BindGroup,
    mesh: &'a BubbleMesh,
}

impl ScenePass<'_, '_> {
    fn draw<T: Pod>(&mut self, pipeline: &Pipeline, instances: &mut GrowableStorage<T>) {
        let count = instances.cpu.len();
        if count == 0 {
            return;
        }
        // Each layer has its own buffer. All writes precede the single queue submission.
        if count > instances.capacity {
            instances.capacity = count.next_power_of_two();
            (instances.gpu, instances.bind_group) = self
                .storage
                .allocate::<T>(instances.label, instances.capacity);
        }
        self.queue
            .write_buffer(&instances.gpu, 0, bytemuck::cast_slice(&instances.cpu));
        self.pass.set_pipeline(&pipeline.raw);
        self.pass.set_bind_group(0, &instances.bind_group, &[]);
        let range = 0..count as u32;
        match pipeline.geometry {
            Geometry::Quad => self.pass.draw(0..4, range),
            Geometry::Wave => self.pass.draw(0..WAVE_VERTICES, range),
            Geometry::FolderSphere => self.pass.draw(0..3, range),
            Geometry::Bubble | Geometry::Folder | Geometry::Burst => {
                self.pass.set_bind_group(1, self.icons, &[]);
                self.pass
                    .set_vertex_buffer(0, self.mesh.vertex_buffer.slice(..));
                self.pass
                    .set_index_buffer(self.mesh.index_buffer.slice(..), IndexFormat::Uint32);
                self.pass.draw_indexed(0..self.mesh.index_count, 0, range);
            }
        }
    }
}

/// Reusable CPU staging and grow-only storage for one layer.
struct GrowableStorage<T: Pod> {
    label: &'static str,
    cpu: Vec<T>,
    gpu: Buffer,
    capacity: usize,
    bind_group: BindGroup,
}

struct StorageFactory<'a> {
    device: &'a Device,
    layout: &'a BindGroupLayout,
    scene: &'a Buffer,
}

impl StorageFactory<'_> {
    fn create<T: Pod>(&self, label: &'static str, capacity: usize) -> GrowableStorage<T> {
        let (gpu, bind_group) = self.allocate::<T>(label, capacity);
        GrowableStorage {
            label,
            cpu: Vec::with_capacity(capacity),
            gpu,
            capacity,
            bind_group,
        }
    }

    fn allocate<T: Pod>(&self, label: &'static str, capacity: usize) -> (Buffer, BindGroup) {
        let gpu = self.device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size: (capacity * size_of::<T>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = self.device.create_bind_group(&BindGroupDescriptor {
            label: Some(label),
            layout: self.layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: self.scene.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: gpu.as_entire_binding(),
                },
            ],
        });
        (gpu, bind_group)
    }
}

struct MsaaTargets {
    width: u32,
    height: u32,
    color: TextureView,
    depth: TextureView,
}

impl MsaaTargets {
    fn begin<'a>(
        &self,
        encoder: &'a mut wgpu::CommandEncoder,
        resolve: &TextureView,
    ) -> wgpu::RenderPass<'a> {
        encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("AppArea single-pass launcher"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &self.color,
                depth_slice: None,
                resolve_target: Some(resolve),
                ops: Operations {
                    load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                view: &self.depth,
                depth_ops: Some(Operations {
                    load: LoadOp::Clear(1.0),
                    store: StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        })
    }
}

/// Launcher layers share one multisampled color and depth pass.
pub struct LauncherRenderer {
    pub(crate) target: ColorTarget,
    bubble_mesh: BubbleMesh,
    mipmap_gen: MipmapGenerator,
    pub icon_array: IconTextureArray,
    labels: LabelRenderer,

    // Pipelines (ALL configured for 4x MSAA + Depth32Float inside the single RenderPass)
    wave_pipeline: Pipeline,
    ripple_pipeline: Pipeline,
    shadow_pipeline: Pipeline,
    bubble_pipeline: Pipeline,
    folder_bubble_pipeline: Pipeline,
    folder_sphere_pipeline: Pipeline,
    chrome_pipeline: Pipeline,
    burst_pipeline: Pipeline,
    dots_pipeline: Pipeline,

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

    msaa_targets: Option<MsaaTargets>,
    active_palette: Option<WavePalette>,
}

impl LauncherRenderer {
    #[must_use]
    pub fn new(
        device: &Device,
        queue: &Queue,
        target: impl Into<ColorTarget>,
        max_texture_array_layers: u32,
        max_anisotropy: u16,
        cache: Option<&PipelineCache>,
    ) -> Self {
        let target = target.into();
        let bubble_mesh = BubbleMesh::new(device);
        let mipmap_gen = MipmapGenerator::new(device, cache);
        let icon_array =
            IconTextureArray::new(device, queue, &mipmap_gen, max_texture_array_layers);
        let labels = LabelRenderer::new(device, queue, target);

        // Bind group layouts (explicit min_binding_size validates buffer layouts once at creation)
        let wave_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Wave BGL"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX_FRAGMENT,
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
                            std::mem::size_of::<SceneUniforms>() as u64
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

        let layout = |label, groups: &[Option<&BindGroupLayout>]| {
            device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let wave_layout = layout("Wave", &[Some(&wave_bgl)]);
        let flat_layout = layout("Scene", &[Some(&instanced_bgl)]);
        let coin_layout = layout("Coins", &[Some(&instanced_bgl), Some(&icon_bgl)]);
        let shader = |label, source: &'static str| {
            device.create_shader_module(ShaderModuleDescriptor {
                label: Some(label),
                source: ShaderSource::Wgsl(source.into()),
            })
        };
        let make = |label, module: &wgpu::ShaderModule, geometry| {
            let layout = match geometry {
                Geometry::Wave => &wave_layout,
                Geometry::Quad | Geometry::FolderSphere => &flat_layout,
                Geometry::Bubble | Geometry::Folder | Geometry::Burst => &coin_layout,
            };
            make_pipeline(device, label, module, layout, geometry, target, cache)
        };
        let flat = |label, source| make(label, &shader(label, source), Geometry::Quad);
        let wave = shader("Wave", launcher_shader!("wave"));
        let bubble = shader("Bubble", launcher_shader!("scene", "coin", "bubble"));
        let folder = shader("Folder", launcher_shader!("scene", "coin", "folder_bubble"));
        let sphere = shader("Folder Sphere", launcher_shader!("scene", "folder_sphere"));

        let storage = StorageFactory {
            device,
            layout: &instanced_bgl,
            scene: &scene_uniform_buf,
        };

        Self {
            target,
            bubble_mesh,
            mipmap_gen,
            icon_array,
            labels,
            wave_pipeline: make("Wave", &wave, Geometry::Wave),
            ripple_pipeline: flat("Ripples", launcher_shader!("scene", "ripple")),
            shadow_pipeline: flat("Shadows", launcher_shader!("scene", "shadow")),
            bubble_pipeline: make("Bubbles", &bubble, Geometry::Bubble),
            folder_bubble_pipeline: make("Closed folders", &folder, Geometry::Folder),
            folder_sphere_pipeline: make("Open folder", &sphere, Geometry::FolderSphere),
            chrome_pipeline: flat("Chrome", launcher_shader!("scene", "sdf", "vita_chrome")),
            burst_pipeline: make("Launch burst", &bubble, Geometry::Burst),
            dots_pipeline: flat("Page dots", launcher_shader!("scene", "dots")),
            wave_uniform_buf,
            wave_bind_group,
            ripples: storage.create("Ripple Instances", 16),
            chrome_back: storage.create("Chrome Back Instances", 16),
            shadows: storage.create("Shadow Instances", 64),
            bubbles: storage.create("Bubble Instances", 64),
            folder_bubbles: storage.create("Folder Bubble Instances", 32),
            chrome_home_badges: storage.create("Chrome Home Badges", 64),
            folder_sphere: storage.create("Folder Sphere Instance", 4),
            chrome_folder_back: storage.create("Chrome Folder Back", 8),
            folder_shadows: storage.create("Folder Member Shadows", 16),
            folder_members: storage.create("Folder Member Bubbles", 16),
            bursts: storage.create("Burst Instances", 16),
            dots: storage.create("Dot Instances", 16),
            chrome_front: storage.create("Chrome Front Instances", 32),
            scene_uniform_buf,
            instanced_bgl,
            icon_bind_group,
            msaa_targets: None,
            active_palette: None,
        }
    }

    pub fn upload_icons(&mut self, device: &Device, queue: &Queue, icons: &[DecodedIcon]) {
        self.icon_array
            .upload_batch(device, queue, &self.mipmap_gen, icons);
    }

    pub fn snap_theme_palette(&mut self, palette: WavePalette) {
        self.active_palette = Some(palette);
    }

    fn ensure_msaa_targets(&mut self, device: &Device, width: u32, height: u32) -> &MsaaTargets {
        let (width, height) = (width.max(1), height.max(1));
        if self
            .msaa_targets
            .as_ref()
            .is_some_and(|t| (t.width, t.height) != (width, height))
        {
            self.msaa_targets = None;
        }
        self.msaa_targets.get_or_insert_with(|| {
            let view = |label, format| {
                device
                    .create_texture(&TextureDescriptor {
                        label: Some(label),
                        size: Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: MSAA_SAMPLE_COUNT,
                        dimension: TextureDimension::D2,
                        format,
                        // Only the resolve target survives the pass. Tile GPUs can keep both
                        // multisampled attachments in tile memory.
                        usage: TextureUsages::RENDER_ATTACHMENT
                            | TextureUsages::TRANSIENT_ATTACHMENT,
                        view_formats: &[],
                    })
                    .create_view(&TextureViewDescriptor::default())
            };
            MsaaTargets {
                width,
                height,
                color: view("Launcher color", self.target.format),
                depth: view("Launcher depth", DEPTH_FORMAT),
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
        drop(targets.begin(&mut encoder, resolve_view));
        queue.submit(Some(encoder.finish()));
    }

    /// Renders all launcher layers in one `wgpu::RenderPass`.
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
        let palette = themes.palette_for(&settings.wave_theme_id);
        self.write_uniforms(queue, vp_pts, physics, settings, palette, dt);
        let labels = self.stage_frame(physics, settings, vp_pts, scale);
        if !labels.is_empty() {
            self.labels
                .prepare(device, queue, width_px, height_px, &labels)?;
        }

        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("AppArea Frame Encoder"),
        });
        {
            let targets = self.ensure_msaa_targets(device, width_px, height_px);
            let mut pass = targets.begin(&mut encoder, resolve_view);
            if physics.background_alpha > 0.001 {
                pass.set_pipeline(&self.wave_pipeline.raw);
                pass.set_bind_group(0, &self.wave_bind_group, &[]);
                pass.draw(0..WAVE_VERTICES, 0..1);
            }

            // Compositing order matters for translucent folders, badges and the launch burst.
            let mut scene = ScenePass {
                pass,
                queue,
                storage: StorageFactory {
                    device,
                    layout: &self.instanced_bgl,
                    scene: &self.scene_uniform_buf,
                },
                icons: &self.icon_bind_group,
                mesh: &self.bubble_mesh,
            };
            scene.draw(&self.ripple_pipeline, &mut self.ripples);
            scene.draw(&self.chrome_pipeline, &mut self.chrome_back);
            scene.draw(&self.shadow_pipeline, &mut self.shadows);
            scene.draw(&self.bubble_pipeline, &mut self.bubbles);
            scene.draw(&self.folder_bubble_pipeline, &mut self.folder_bubbles);
            scene.draw(&self.dots_pipeline, &mut self.dots);
            scene.draw(&self.chrome_pipeline, &mut self.chrome_home_badges);
            scene.draw(&self.folder_sphere_pipeline, &mut self.folder_sphere);
            scene.draw(&self.chrome_pipeline, &mut self.chrome_folder_back);
            scene.draw(&self.shadow_pipeline, &mut self.folder_shadows);
            scene.draw(&self.bubble_pipeline, &mut self.folder_members);
            scene.draw(&self.burst_pipeline, &mut self.bursts);
            scene.draw(&self.chrome_pipeline, &mut self.chrome_front);
            if !labels.is_empty() {
                self.labels.render(&mut scene.pass)?;
            }
        }

        queue.submit(Some(encoder.finish()));
        if !labels.is_empty() {
            self.labels.trim_atlas();
        }
        Ok(())
    }
}

fn make_pipeline(
    device: &Device,
    label: &str,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    geometry: Geometry,
    target: ColorTarget,
    cache: Option<&PipelineCache>,
) -> Pipeline {
    let coin = matches!(
        geometry,
        Geometry::Bubble | Geometry::Folder | Geometry::Burst
    );
    let buffers = [Some(BubbleMesh::vertex_layout())];
    let write_depth = matches!(geometry, Geometry::Bubble | Geometry::Burst);
    let compare = if coin {
        CompareFunction::LessEqual
    } else {
        CompareFunction::Always
    };
    let fragment = if matches!(geometry, Geometry::Burst) {
        "fs_burst"
    } else {
        "fs_main"
    };
    let segments =
        matches!(geometry, Geometry::Wave).then_some(("WAVE_SEGMENTS", f64::from(WAVE_SEGMENTS)));
    let raw = device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: PipelineCompilationOptions {
                constants: segments.as_slice(),
                ..Default::default()
            },
            buffers: if coin { &buffers } else { &[] },
        },
        fragment: Some(FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: PipelineCompilationOptions {
                constants: &target.shader_constants(),
                ..Default::default()
            },
            targets: &[Some(ColorTargetState {
                format: target.format,
                blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: ColorWrites::ALL,
            })],
        }),
        primitive: PrimitiveState {
            topology: if matches!(geometry, Geometry::Quad | Geometry::Wave) {
                wgpu::PrimitiveTopology::TriangleStrip
            } else {
                wgpu::PrimitiveTopology::TriangleList
            },
            cull_mode: coin.then_some(Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(launcher_depth(write_depth, compare)),
        multisample: LAUNCHER_MSAA,
        multiview_mask: None,
        cache,
    });
    Pipeline { raw, geometry }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_buffer_strides_match_wgsl() {
        assert_eq!(size_of::<WaveUniforms>(), 144);
        assert_eq!(size_of::<SceneUniforms>(), 96);
        assert_eq!(size_of::<RippleInstance>(), 32);
        assert_eq!(size_of::<ShadowInstance>(), 32);
        assert_eq!(size_of::<CoinTransform>(), 88);
        assert_eq!(size_of::<BubbleInstance>(), 96);
        assert_eq!(size_of::<FolderBubbleInstance>(), 144);
        assert_eq!(size_of::<FolderSphereInstance>(), 16);
        assert_eq!(size_of::<ChromeInstance>(), 48);
        assert_eq!(size_of::<DotInstance>(), 32);
    }
}
