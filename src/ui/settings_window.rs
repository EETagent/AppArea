mod pages;

use std::collections::HashMap;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use glyphon::{
    Attrs, Buffer, Cache, Color as GlyphonColor, Family, FontSystem, Metrics, Resolution, Shaping,
    SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Viewport, Weight, Wrap,
};
use wgpu::{
    AddressMode, BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout,
    BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingResource, BindingType, BlendState,
    Buffer as GpuBuffer, BufferBindingType, BufferDescriptor, BufferUsages, ColorTargetState,
    ColorWrites, CommandEncoderDescriptor, CurrentSurfaceTexture, Extent3d, FilterMode,
    FragmentState, FrontFace, LoadOp, MipmapFilterMode, MultisampleState, Operations,
    PipelineLayoutDescriptor, PolygonMode, PrimitiveState, PrimitiveTopology,
    RenderPassColorAttachment, RenderPassDescriptor, RenderPipeline, RenderPipelineDescriptor,
    Sampler, SamplerBindingType, SamplerDescriptor, ShaderModuleDescriptor, ShaderSource,
    ShaderStages, StoreOp, Surface, SurfaceConfiguration, Texture, TextureDescriptor,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView,
    TextureViewDescriptor, TextureViewDimension, VertexState,
};
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey, PhysicalKey};
use crate::ui::hotkey::ShortcutEditor;
use winit::window::{Window, WindowAttributes};

use crate::config::i18n::{AppLanguage, L10n, ResolvedLanguage};
use crate::config::settings::{
    AudioSourceMode, GridPattern, MAX_CUSTOM_GRID_COLUMNS, MAX_CUSTOM_GRID_ROWS,
    MIN_CUSTOM_GRID_COLUMNS, MIN_CUSTOM_GRID_ROWS, MotionFeelPreset, VitaSettings,
};
use crate::config::themes::ThemeRegistry;
use crate::renderer::RendererError;
use crate::renderer::context::GpuContext;

const UI_RECT_SHADER: &str = include_str!("../../assets/shaders/ui_rect.wgsl");
const UI_PLANE_SHADER: &str = include_str!("../../assets/shaders/ui_plane.wgsl");

const HEADER_HEIGHT: f32 = 60.0;
const SUBPAGE_LEFT_INSET: f32 = 164.0;
const SUBPAGE_RIGHT_INSET: f32 = 104.0;
const PICKER_WIDTH: f32 = 286.0;
const SCROLLBAR_WIDTH: f32 = 4.5;
const TOUCH_SCROLL_SLOP_PT: f32 = 8.0;
const BACK_ORB_DIAMETER: f32 = 110.0;
const BACK_ORB_OFFSET_X: f32 = -42.0;
const BACK_ORB_TOP_FROM_BOTTOM: f32 = 72.0;
const BACK_ORB_HIT_RADIUS_PAD: f32 = 3.0;

const SHAPE_RECT: f32 = 0.0;
const SHAPE_CHECKMARK: f32 = 1.0;
const SHAPE_CHEVRON: f32 = 2.0;
const SHAPE_BACK_ARROW: f32 = 3.0;
const SHAPE_TOOLBOX: f32 = 4.0;
const SHAPE_BACK_ORB: f32 = 5.0;
const SHAPE_FEATHER_BAR: f32 = 6.0;
const SHAPE_WRENCH_MEDALLION: f32 = 7.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsPage {
    Root,
    ThemeAndDisplay,
    GridDensity,
    MotionAndAudio,
    LanguageAndSystem,
    Developer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DevCategory {
    Layout,
    Wave,
    Motion,
    Physics,
    Optics,
}

impl DevCategory {
    const ALL: [Self; 5] = [
        Self::Layout,
        Self::Wave,
        Self::Motion,
        Self::Physics,
        Self::Optics,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivePicker {
    WaveTheme,
    GridPreset,
    GridRows,
    GridColumns,
    MotionFeel,
    AudioSource,
    Language,
    DevCategory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowIconKind {
    Theme,
    Grid,
    MotionAudio,
    Language,
    Developer,
    Sliders,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsCommand {
    OpenLoginSettings,
    RescanApps,
    SortAppsAz,
    ResetLayoutOrder,
    OpenAudioFolder,
    ReloadAudioPack,
    Close,
    Quit,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct UiGlobalsUniform {
    viewport_px: [f32; 2],
    _pad0: [f32; 2],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct UiRectInstance {
    rect_px: [f32; 4],
    clip_px: [f32; 4],
    color_top: [f32; 4],
    color_bottom: [f32; 4],
    border_color: [f32; 4],
    params: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct ParentPlaneUniforms {
    mvp: [[f32; 4]; 4],
    fade_params: [f32; 4],
}

#[derive(Debug, Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    const fn right(self) -> f32 {
        self.x + self.w
    }

    const fn bottom(self) -> f32 {
        self.y + self.h
    }

    fn contains(self, pt: [f32; 2]) -> bool {
        pt[0] >= self.x && pt[0] <= self.right() && pt[1] >= self.y && pt[1] <= self.bottom()
    }

    fn intersect(self, other: Self) -> Self {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right()).max(x0);
        let y1 = self.bottom().min(other.bottom()).max(y0);
        Self::new(x0, y0, x1 - x0, y1 - y0)
    }

    fn expand(self, dx: f32, dy: f32) -> Self {
        Self::new(
            self.x - dx,
            self.y - dy,
            self.w + dx * 2.0,
            self.h + dy * 2.0,
        )
    }
}

#[derive(Debug, Clone, Copy)]
enum HitRegion {
    Rect(Rect),
    Circle {
        cx: f32,
        cy: f32,
        radius: f32,
        bounds: Rect,
    },
}

impl HitRegion {
    fn contains(self, pt: [f32; 2]) -> bool {
        match self {
            Self::Rect(r) => r.contains(pt),
            Self::Circle {
                cx,
                cy,
                radius,
                bounds,
            } => {
                if !bounds.contains(pt) {
                    return false;
                }
                let dx = pt[0] - cx;
                let dy = pt[1] - cy;
                dx * dx + dy * dy <= radius * radius
            }
        }
    }
}

const fn back_orb_rect(height_pt: f32) -> Rect {
    Rect::new(
        BACK_ORB_OFFSET_X,
        height_pt - BACK_ORB_TOP_FROM_BOTTOM,
        BACK_ORB_DIAMETER,
        BACK_ORB_DIAMETER,
    )
}

const fn back_button_region(width_pt: f32, height_pt: f32) -> HitRegion {
    let orb = back_orb_rect(height_pt);
    let radius = BACK_ORB_DIAMETER * 0.5;
    HitRegion::Circle {
        cx: orb.x + radius,
        cy: orb.y + radius,
        radius: radius + BACK_ORB_HIT_RADIUS_PAD,
        bounds: Rect::new(0.0, 0.0, width_pt, height_pt),
    }
}

fn parent_peek_rect(width_pt: f32, height_pt: f32) -> Rect {
    Rect::new(
        0.0,
        HEADER_HEIGHT,
        (SUBPAGE_LEFT_INSET - 12.0).min(width_pt).max(0.0),
        (height_pt - HEADER_HEIGHT).max(0.0),
    )
}

#[derive(Debug, Clone, Copy)]
struct UiColor {
    r: u8,
    g: u8,
    b: u8,
    a: f32,
}

impl UiColor {
    const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self { r, g, b, a }
    }

    fn from_rgb_f32(rgb: [f32; 3], a: f32) -> Self {
        Self {
            r: (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            g: (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            b: (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            a,
        }
    }

    fn to_gpu(self, target_is_srgb: bool) -> [f32; 4] {
        let r = f32::from(self.r) / 255.0;
        let g = f32::from(self.g) / 255.0;
        let b = f32::from(self.b) / 255.0;
        if target_is_srgb {
            [
                srgb_to_linear(r),
                srgb_to_linear(g),
                srgb_to_linear(b),
                self.a.clamp(0.0, 1.0),
            ]
        } else {
            [r, g, b, self.a.clamp(0.0, 1.0)]
        }
    }

    fn to_glyphon(self) -> GlyphonColor {
        GlyphonColor::rgba(
            self.r,
            self.g,
            self.b,
            (self.a.clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy)]
struct TextOptions {
    size_pt: f32,
    bold: bool,
    mono: bool,
    align: TextAlign,
    v_center: bool,
    wrap: bool,
    shadow: bool,
    color: UiColor,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TextCacheKey {
    text: String,
    font_size_tenths: u16,
    bold: bool,
    mono: bool,
    max_width_px: u16,
}

struct CachedText {
    buffer: Buffer,
    width_px: f32,
    height_px: f32,
}

struct UiTextCmd {
    key: TextCacheKey,
    rect_pt: Rect,
    clip_pt: Rect,
    align: TextAlign,
    v_center: bool,
    shadow: bool,
    color: UiColor,
}

#[derive(Debug, Default)]
struct UiInputState {
    shortcuts: ShortcutEditor,
    login_failed: bool,
    pointer_pos: Option<[f32; 2]>,
    mouse_down: bool,
    just_pressed_pos: Option<[f32; 2]>,
    pressed_pos: Option<[f32; 2]>,
    click_pos: Option<[f32; 2]>,
    active_slider: Option<u64>,
    active_scrollbar: bool,
    scrollbar_grab_offset_y: f32,
    scroll_y: f32,
    max_scroll: f32,
    picker_scroll_y: f32,
    picker_max_scroll: f32,
    touch_id: Option<u64>,
    touch_start_pos: [f32; 2],
    touch_start_scroll_y: f32,
    touch_is_scrolling: bool,
    touch_scrolling_picker: bool,
    escape_pressed: bool,
    back_pressed: bool,
}

impl UiInputState {
    fn end_frame(&mut self) {
        self.just_pressed_pos = None;
        self.click_pos = None;
        self.escape_pressed = false;
        self.back_pressed = false;
        if !self.mouse_down && self.touch_id.is_none() {
            self.pressed_pos = None;
            self.active_slider = None;
            self.active_scrollbar = false;
        }
    }

    fn reset_scroll(&mut self) {
        self.scroll_y = 0.0;
        self.active_slider = None;
        self.active_scrollbar = false;
    }

    fn reset_picker_scroll(&mut self) {
        self.picker_scroll_y = 0.0;
        self.picker_max_scroll = 0.0;
    }
}

struct ParentOffscreenTarget {
    width_px: u32,
    height_px: u32,
    _texture: Texture,
    view: TextureView,
    bind_group: BindGroup,
}

/// Reusable zero-dependency GPU renderer for the 1:1 authentic PS Vita Settings UI
/// (`ui_rect.wgsl` + `ui_plane.wgsl` + `glyphon`), sharing `Arc<wgpu::Device>` & `Arc<wgpu::Queue>`.
struct SettingsUiGpu {
    surface_format: TextureFormat,
    rect_pipeline: RenderPipeline,
    rect_bgl: BindGroupLayout,
    globals_buf: GpuBuffer,
    rect_buf: GpuBuffer,
    rect_capacity: usize,
    rect_bind_group: BindGroup,

    // Real 3D perspective-rotated parent menu plane (receding on left edge like PS Vita hardware)
    plane_pipeline: RenderPipeline,
    plane_bgl: BindGroupLayout,
    plane_uniform_buf: GpuBuffer,
    plane_sampler: Sampler,
    parent_target: Option<ParentOffscreenTarget>,

    font_system: FontSystem,
    swash_cache: SwashCache,
    text_viewport: Viewport,
    text_atlas: TextAtlas,
    text_renderer: TextRenderer,
    parent_text_renderer: TextRenderer,
    text_cache: HashMap<TextCacheKey, CachedText>,
}

impl SettingsUiGpu {
    fn new(gpu: &GpuContext, surface_format: TextureFormat) -> Self {
        let device = &gpu.device;
        let queue = &gpu.queue;

        let rect_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("AppArea Settings UI SDF Shader"),
            source: ShaderSource::Wgsl(UI_RECT_SHADER.into()),
        });

        let rect_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Settings UI Rect BGL"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::VERTEX,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });

        let rect_pl = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Settings UI Rect Pipeline Layout"),
            bind_group_layouts: &[Some(&rect_bgl)],
            immediate_size: 0,
        });

        let rect_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Settings UI Rect Pipeline"),
            layout: Some(&rect_pl),
            vertex: VertexState {
                module: &rect_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: None,
            multisample: MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            fragment: Some(FragmentState {
                module: &rect_shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format: surface_format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: gpu.pipeline_cache.as_ref(),
        });

        let globals_buf = device.create_buffer(&BufferDescriptor {
            label: Some("Settings UI Globals"),
            size: std::mem::size_of::<UiGlobalsUniform>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let rect_buf = device.create_buffer(&BufferDescriptor {
            label: Some("Settings UI Rects"),
            size: (INITIAL_RECT_CAPACITY * std::mem::size_of::<UiRectInstance>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let rect_bind_group = Self::make_rect_bg(device, &rect_bgl, &globals_buf, &rect_buf);

        // 3D Perspective Parent-Menu Plane pipeline
        let plane_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("AppArea Settings 3D Parent Plane Shader"),
            source: ShaderSource::Wgsl(UI_PLANE_SHADER.into()),
        });
        let plane_bgl = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("Settings 3D Parent Plane BGL"),
            entries: &[
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: BindingType::Buffer {
                        ty: BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: ShaderStages::FRAGMENT,
                    ty: BindingType::Sampler(SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let plane_pl = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("Settings 3D Parent Plane PL"),
            bind_group_layouts: &[Some(&plane_bgl)],
            immediate_size: 0,
        });
        let plane_pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("Settings 3D Parent Plane Pipeline"),
            layout: Some(&plane_pl),
            vertex: VertexState {
                module: &plane_shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: None,
            multisample: MultisampleState {
                count: 1,
                mask: !0,
                alpha_to_coverage_enabled: false,
            },
            fragment: Some(FragmentState {
                module: &plane_shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format: surface_format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: gpu.pipeline_cache.as_ref(),
        });

        let plane_uniform_buf = device.create_buffer(&BufferDescriptor {
            label: Some("Settings 3D Parent Plane Uniforms"),
            size: std::mem::size_of::<ParentPlaneUniforms>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let plane_sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Settings 3D Parent Plane Sampler"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            address_mode_w: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            mipmap_filter: MipmapFilterMode::Linear,
            anisotropy_clamp: gpu.max_anisotropy.clamp(1, 8),
            ..Default::default()
        });

        let font_system = FontSystem::new();
        let swash_cache = SwashCache::new();
        let glyph_cache = Cache::new(device);
        let text_viewport = Viewport::new(device, &glyph_cache);
        let mut text_atlas = TextAtlas::new(device, queue, &glyph_cache, surface_format);
        let text_renderer =
            TextRenderer::new(&mut text_atlas, device, MultisampleState::default(), None);
        let parent_text_renderer =
            TextRenderer::new(&mut text_atlas, device, MultisampleState::default(), None);

        Self {
            surface_format,
            rect_pipeline,
            rect_bgl,
            globals_buf,
            rect_buf,
            rect_capacity: INITIAL_RECT_CAPACITY,
            rect_bind_group,
            plane_pipeline,
            plane_bgl,
            plane_uniform_buf,
            plane_sampler,
            parent_target: None,
            font_system,
            swash_cache,
            text_viewport,
            text_atlas,
            text_renderer,
            parent_text_renderer,
            text_cache: HashMap::with_capacity(160),
        }
    }

    fn make_rect_bg(
        device: &wgpu::Device,
        layout: &BindGroupLayout,
        globals: &GpuBuffer,
        rects: &GpuBuffer,
    ) -> BindGroup {
        device.create_bind_group(&BindGroupDescriptor {
            label: Some("Settings UI Rect BG"),
            layout,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: rects.as_entire_binding(),
                },
            ],
        })
    }

    fn ensure_rect_capacity(&mut self, device: &wgpu::Device, needed: usize) {
        if needed <= self.rect_capacity {
            return;
        }
        let next_cap = needed.next_power_of_two().max(384);
        self.rect_buf = device.create_buffer(&BufferDescriptor {
            label: Some("Settings UI Rects"),
            size: (next_cap * std::mem::size_of::<UiRectInstance>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.rect_capacity = next_cap;
        self.rect_bind_group =
            Self::make_rect_bg(device, &self.rect_bgl, &self.globals_buf, &self.rect_buf);
    }

    fn ensure_parent_target(&mut self, device: &wgpu::Device, width_px: u32, height_px: u32) {
        let w = width_px.max(1);
        let h = height_px.max(1);
        if self
            .parent_target
            .as_ref()
            .is_some_and(|t| t.width_px == w && t.height_px == h)
        {
            return;
        }
        let texture = device.create_texture(&TextureDescriptor {
            label: Some("Settings 3D Parent Menu Offscreen"),
            size: Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: self.surface_format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Settings 3D Parent Plane BG"),
            layout: &self.plane_bgl,
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: self.plane_uniform_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(&view),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(&self.plane_sampler),
                },
            ],
        });
        self.parent_target = Some(ParentOffscreenTarget {
            width_px: w,
            height_px: h,
            _texture: texture,
            view,
            bind_group,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_text_list(
        font_system: &mut FontSystem,
        swash_cache: &mut SwashCache,
        text_atlas: &mut TextAtlas,
        text_viewport: &Viewport,
        renderer: &mut TextRenderer,
        text_cache: &mut HashMap<TextCacheKey, CachedText>,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w_px: u32,
        h_px: u32,
        scale_factor: f32,
        cmds: &[UiTextCmd],
    ) {
        if text_cache.len() > 640 {
            text_cache.clear();
        }
        for cmd in cmds {
            if !text_cache.contains_key(&cmd.key) {
                let shaped = shape_ui_text(font_system, &cmd.key);
                text_cache.insert(cmd.key.clone(), shaped);
            }
        }

        let mut text_areas: Vec<TextArea<'_>> = Vec::with_capacity(cmds.len() * 2);
        for cmd in cmds {
            let Some(cached) = text_cache.get(&cmd.key) else {
                continue;
            };
            let rect_x = cmd.rect_pt.x * scale_factor;
            let rect_y = cmd.rect_pt.y * scale_factor;
            let rect_w = cmd.rect_pt.w * scale_factor;
            let rect_h = cmd.rect_pt.h * scale_factor;

            let left = match cmd.align {
                TextAlign::Left => rect_x,
                TextAlign::Center => rect_x + (rect_w - cached.width_px) * 0.5,
                TextAlign::Right => rect_x + rect_w - cached.width_px,
            };
            let top = if cmd.v_center {
                rect_y + (rect_h - cached.height_px) * 0.5
            } else {
                rect_y
            };

            let clip = cmd.clip_pt;
            let bounds = TextBounds {
                left: (clip.x * scale_factor).floor().max(0.0) as i32,
                top: (clip.y * scale_factor).floor().max(0.0) as i32,
                right: (clip.right() * scale_factor).ceil().min(w_px as f32) as i32,
                bottom: (clip.bottom() * scale_factor).ceil().min(h_px as f32) as i32,
            };
            if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
                continue;
            }

            if cmd.shadow {
                let sh_a = ((cmd.color.a * 0.42).clamp(0.0, 1.0) * 255.0).round() as u8;
                text_areas.push(TextArea {
                    buffer: &cached.buffer,
                    left,
                    top: top + 1.0 * scale_factor,
                    scale: 1.0,
                    bounds,
                    default_color: GlyphonColor::rgba(0, 32, 8, sh_a),
                    custom_glyphs: &[],
                });
            }

            text_areas.push(TextArea {
                buffer: &cached.buffer,
                left,
                top,
                scale: 1.0,
                bounds,
                default_color: cmd.color.to_glyphon(),
                custom_glyphs: &[],
            });
        }

        let _ = renderer.prepare(
            device,
            queue,
            font_system,
            text_atlas,
            text_viewport,
            text_areas,
            swash_cache,
        );
    }

    fn render_to_view(
        &mut self,
        gpu: &GpuContext,
        view: &TextureView,
        [width_px, height_px]: [u32; 2],
        scale_factor: f32,
        ui: &SettingsView,
        frame: &FrameBuildOutput,
    ) {
        let FrameBuildOutput {
            bg_rect_count,
            has_parent_plane,
            ..
        } = *frame;
        let w_px = width_px.max(1);
        let h_px = height_px.max(1);
        let globals = UiGlobalsUniform {
            viewport_px: [w_px as f32, h_px as f32],
            _pad0: [0.0, 0.0],
        };
        gpu.queue
            .write_buffer(&self.globals_buf, 0, bytemuck::bytes_of(&globals));

        self.text_viewport.update(
            &gpu.queue,
            Resolution {
                width: w_px,
                height: h_px,
            },
        );

        let mut encoder = gpu
            .device
            .create_command_encoder(&CommandEncoderDescriptor {
                label: Some("AppArea Settings UI Encoder"),
            });

        // Pass 1 (Sub-pages only): render crisp parent Root menu onto transparent offscreen texture,
        // then upload 3D perspective MVP for the Y-rotated left depth plane!
        let parent_rect_count = ui.parent_rects.len();
        let main_rect_count = ui.rects.len();
        let total_rects = main_rect_count
            + if has_parent_plane {
                parent_rect_count
            } else {
                0
            };
        if total_rects > 0 {
            self.ensure_rect_capacity(&gpu.device, total_rects);
            if main_rect_count > 0 {
                gpu.queue
                    .write_buffer(&self.rect_buf, 0, bytemuck::cast_slice(&ui.rects));
            }
            if has_parent_plane && parent_rect_count > 0 {
                let offset_bytes = (main_rect_count * std::mem::size_of::<UiRectInstance>()) as u64;
                gpu.queue.write_buffer(
                    &self.rect_buf,
                    offset_bytes,
                    bytemuck::cast_slice(&ui.parent_rects),
                );
            }
        }

        if has_parent_plane {
            self.ensure_parent_target(&gpu.device, w_px, h_px);
            Self::prepare_text_list(
                &mut self.font_system,
                &mut self.swash_cache,
                &mut self.text_atlas,
                &self.text_viewport,
                &mut self.parent_text_renderer,
                &mut self.text_cache,
                &gpu.device,
                &gpu.queue,
                w_px,
                h_px,
                scale_factor,
                &ui.parent_texts,
            );

            // Compute exact 3D right-handed perspective MVP hinging the parent screen cleanly on
            // the far-left edge and swinging backward into -Z at +77° (1:1 PS Vita HENkaku depth,
            // tapering out smoothly before reaching sub-page icons at `SUBPAGE_LEFT_INSET`).
            let aspect = (w_px as f32 / h_px as f32).max(0.5);
            let fov_y = 44.0_f32.to_radians();
            let cam_z = 0.5 / (fov_y * 0.5).tan();
            let proj = glam::camera::rh::proj::directx::perspective(fov_y, aspect, 0.05, 10.0);
            let view_mat = glam::camera::rh::view::look_at_mat4(
                Vec3::new(0.0, 0.0, cam_z),
                Vec3::ZERO,
                Vec3::Y,
            );
            let hinge = Vec3::new(-aspect * 0.50, -0.01, -0.02);
            let model = Mat4::from_translation(hinge)
                * Mat4::from_rotation_y(77.0_f32.to_radians())
                * Mat4::from_scale(Vec3::new(aspect, 1.0, 1.0));
            let plane_u = ParentPlaneUniforms {
                mvp: (proj * view_mat * model).to_cols_array_2d(),
                fade_params: [0.28, 0.02, 0.28, 0.0],
            };
            gpu.queue
                .write_buffer(&self.plane_uniform_buf, 0, bytemuck::bytes_of(&plane_u));

            if let Some(target) = &self.parent_target {
                let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                    label: Some("AppArea Settings Parent Offscreen Pass"),
                    color_attachments: &[Some(RenderPassColorAttachment {
                        view: &target.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: Operations {
                            load: LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });

                if parent_rect_count > 0 {
                    pass.set_pipeline(&self.rect_pipeline);
                    pass.set_bind_group(0, &self.rect_bind_group, &[]);
                    let start = main_rect_count as u32;
                    pass.draw(0..6, start..(start + parent_rect_count as u32));
                }
                let _ = self.parent_text_renderer.render(
                    &self.text_atlas,
                    &self.text_viewport,
                    &mut pass,
                );
            }
        }

        // Prepare foreground text for the main Settings render pass
        Self::prepare_text_list(
            &mut self.font_system,
            &mut self.swash_cache,
            &mut self.text_atlas,
            &self.text_viewport,
            &mut self.text_renderer,
            &mut self.text_cache,
            &gpu.device,
            &gpu.queue,
            w_px,
            h_px,
            scale_factor,
            &ui.texts,
        );

        let clear_col = UiColor::rgb(3, 98, 16).to_gpu(self.surface_format.is_srgb());
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                label: Some("AppArea Settings Main Pass"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color {
                            r: f64::from(clear_col[0]),
                            g: f64::from(clear_col[1]),
                            b: f64::from(clear_col[2]),
                            a: 1.0,
                        }),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            let bg_end = bg_rect_count.min(main_rect_count) as u32;
            // 1. Emerald backdrop gradient + toolbox watermark
            if bg_end > 0 {
                pass.set_pipeline(&self.rect_pipeline);
                pass.set_bind_group(0, &self.rect_bind_group, &[]);
                pass.draw(0..6, 0..bg_end);
            }

            // 2. Real 3D perspective-rotated parent menu plane on the left edge
            if has_parent_plane && let Some(target) = &self.parent_target {
                pass.set_pipeline(&self.plane_pipeline);
                pass.set_bind_group(0, &target.bind_group, &[]);
                pass.draw(0..6, 0..1);
            }

            // 3. Active foreground sub-page / root rows, Back orb, and optional dark picker drawer
            if main_rect_count as u32 > bg_end {
                pass.set_pipeline(&self.rect_pipeline);
                pass.set_bind_group(0, &self.rect_bind_group, &[]);
                pass.draw(0..6, bg_end..main_rect_count as u32);
            }

            // 4. Crisp batched Retina foreground text (both main page & dark picker drawer)
            let _ = self
                .text_renderer
                .render(&self.text_atlas, &self.text_viewport, &mut pass);
        }

        gpu.queue.submit(std::iter::once(encoder.finish()));
    }
}

fn shape_ui_text(font_system: &mut FontSystem, key: &TextCacheKey) -> CachedText {
    let font_size_px = (f32::from(key.font_size_tenths) / 10.0).max(8.0);
    let line_height_px = (font_size_px * 1.30).max(font_size_px + 3.0);
    let max_w = if key.max_width_px == 0 {
        None
    } else {
        Some(f32::from(key.max_width_px))
    };

    let mut buffer = Buffer::new(font_system, Metrics::new(font_size_px, line_height_px));
    buffer.set_wrap(if max_w.is_some() {
        Wrap::WordOrGlyph
    } else {
        Wrap::None
    });
    buffer.set_size(max_w, None);
    let attrs = Attrs::new()
        .family(if key.mono {
            Family::Monospace
        } else {
            Family::SansSerif
        })
        .weight(if key.bold {
            Weight::SEMIBOLD
        } else {
            Weight::NORMAL
        });
    buffer.set_text(&key.text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);

    let mut max_line_w = 0.0_f32;
    let mut lines = 0usize;
    for run in buffer.layout_runs() {
        max_line_w = max_line_w.max(run.line_w);
        lines += 1;
    }
    let height_px = (lines.max(1) as f32) * line_height_px;
    CachedText {
        buffer,
        width_px: max_line_w,
        height_px,
    }
}

/// Immediate-mode PS Vita Settings UI painter operating in logical points (`pt`).
struct UiPainter<'a> {
    rects: &'a mut Vec<UiRectInstance>,
    texts: &'a mut Vec<UiTextCmd>,
    input: &'a mut UiInputState,
    scale_factor: f32,
    surface_is_srgb: bool,
    clip_stack: Vec<Rect>,
    occluders: Vec<HitRegion>,
    window_rect: Rect,
    interaction_enabled: bool,
    needs_followup_redraw: bool,
}

impl<'a> UiPainter<'a> {
    fn new(
        rects: &'a mut Vec<UiRectInstance>,
        texts: &'a mut Vec<UiTextCmd>,
        input: &'a mut UiInputState,
        width_pt: f32,
        height_pt: f32,
        scale_factor: f32,
        surface_is_srgb: bool,
    ) -> Self {
        rects.clear();
        texts.clear();
        let window_rect = Rect::new(0.0, 0.0, width_pt, height_pt);
        Self {
            rects,
            texts,
            input,
            scale_factor,
            surface_is_srgb,
            clip_stack: vec![window_rect],
            occluders: Vec::new(),
            window_rect,
            interaction_enabled: true,
            needs_followup_redraw: false,
        }
    }

    fn current_clip(&self) -> Rect {
        self.clip_stack.last().copied().unwrap_or(self.window_rect)
    }

    fn push_clip(&mut self, rect: Rect) {
        let next = self.current_clip().intersect(rect);
        self.clip_stack.push(next);
    }

    fn pop_clip(&mut self) {
        if self.clip_stack.len() > 1 {
            self.clip_stack.pop();
        }
    }

    fn push_occluder(&mut self, region: HitRegion) {
        self.occluders.push(region);
    }

    fn clear_occluders(&mut self) {
        self.occluders.clear();
    }

    fn is_occluded(&self, pt: [f32; 2]) -> bool {
        self.occluders.iter().any(|r| r.contains(pt))
    }

    fn hit_point_in(&self, pt: [f32; 2], region: HitRegion) -> bool {
        self.current_clip().contains(pt) && region.contains(pt) && !self.is_occluded(pt)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_primitive(
        &mut self,
        rect: Rect,
        top: UiColor,
        bottom: UiColor,
        border: UiColor,
        radius_pt: f32,
        border_pt: f32,
        blur_pt: f32,
        shape_kind: f32,
    ) {
        let clip = self.current_clip();
        let pad = blur_pt.max(0.0);
        let expanded = rect.expand(pad, pad);
        if rect.w <= 0.0
            || rect.h <= 0.0
            || expanded.right() < clip.x
            || expanded.x > clip.right()
            || expanded.bottom() < clip.y
            || expanded.y > clip.bottom()
        {
            return;
        }
        let s = self.scale_factor;
        self.rects.push(UiRectInstance {
            rect_px: [rect.x * s, rect.y * s, rect.w * s, rect.h * s],
            clip_px: [clip.x * s, clip.y * s, clip.right() * s, clip.bottom() * s],
            color_top: top.to_gpu(self.surface_is_srgb),
            color_bottom: bottom.to_gpu(self.surface_is_srgb),
            border_color: border.to_gpu(self.surface_is_srgb),
            params: [radius_pt * s, border_pt * s, blur_pt * s, shape_kind],
        });
    }

    /// Emits a shader primitive with unitless / HiDPI-invariant `params` (e.g. `SHAPE_BACK_ORB`
    /// specular strength or `SHAPE_FEATHER_BAR` normalized horizontal feather distances).
    fn push_raw_primitive(
        &mut self,
        rect: Rect,
        top: UiColor,
        bottom: UiColor,
        border: UiColor,
        params: [f32; 4],
    ) {
        let clip = self.current_clip();
        if rect.w <= 0.0
            || rect.h <= 0.0
            || rect.right() < clip.x
            || rect.x > clip.right()
            || rect.bottom() < clip.y
            || rect.y > clip.bottom()
        {
            return;
        }
        let s = self.scale_factor;
        self.rects.push(UiRectInstance {
            rect_px: [rect.x * s, rect.y * s, rect.w * s, rect.h * s],
            clip_px: [clip.x * s, clip.y * s, clip.right() * s, clip.bottom() * s],
            color_top: top.to_gpu(self.surface_is_srgb),
            color_bottom: bottom.to_gpu(self.surface_is_srgb),
            border_color: border.to_gpu(self.surface_is_srgb),
            params,
        });
    }

    /// Horizontally feathered PS Vita glass bar / hairline tapering smoothly to alpha 0 at ends.
    fn feather_bar(
        &mut self,
        rect: Rect,
        top: UiColor,
        bottom: UiColor,
        feather_l: f32,
        feather_r: f32,
    ) {
        self.push_raw_primitive(
            rect,
            top,
            bottom,
            UiColor::rgba(0, 0, 0, 0.0),
            [feather_l, feather_r, 0.0, SHAPE_FEATHER_BAR],
        );
    }

    fn rect_grad(
        &mut self,
        rect: Rect,
        top: UiColor,
        bottom: UiColor,
        border: UiColor,
        radius_pt: f32,
        border_pt: f32,
    ) {
        self.push_primitive(
            rect, top, bottom, border, radius_pt, border_pt, 0.0, SHAPE_RECT,
        );
    }

    fn rect_solid(&mut self, rect: Rect, color: UiColor, radius_pt: f32) {
        self.rect_grad(
            rect,
            color,
            color,
            UiColor::rgba(0, 0, 0, 0.0),
            radius_pt,
            0.0,
        );
    }

    fn rect_glow(&mut self, rect: Rect, color: UiColor, radius_pt: f32, blur_pt: f32) {
        self.push_primitive(
            rect,
            color,
            color,
            UiColor::rgba(0, 0, 0, 0.0),
            radius_pt,
            0.0,
            blur_pt.max(1.0),
            SHAPE_RECT,
        );
    }

    fn draw_text(&mut self, text: &str, rect: Rect, opts: TextOptions) {
        let clip = self.current_clip();
        if rect.bottom() < clip.y || rect.y > clip.bottom() || text.is_empty() {
            return;
        }
        let font_size_px = opts.size_pt * self.scale_factor;
        let font_size_tenths = (font_size_px * 10.0).round().clamp(80.0, 6000.0) as u16;
        let max_width_px = if opts.wrap {
            (rect.w * self.scale_factor).round().clamp(16.0, 65000.0) as u16
        } else {
            0
        };
        self.texts.push(UiTextCmd {
            key: TextCacheKey {
                text: text.to_owned(),
                font_size_tenths,
                bold: opts.bold,
                mono: opts.mono,
                max_width_px,
            },
            rect_pt: rect,
            clip_pt: clip,
            align: opts.align,
            v_center: opts.v_center,
            shadow: opts.shadow,
            color: opts.color,
        });
    }

    fn label(
        &mut self,
        text: &str,
        rect: Rect,
        size_pt: f32,
        bold: bool,
        align: TextAlign,
        color: UiColor,
    ) {
        self.draw_text(
            text,
            rect,
            TextOptions {
                size_pt,
                bold,
                mono: false,
                align,
                v_center: true,
                wrap: false,
                shadow: true,
                color,
            },
        );
    }

    fn is_hovered_region(&self, region: HitRegion) -> bool {
        if !self.interaction_enabled {
            return false;
        }
        self.input
            .pointer_pos
            .is_some_and(|p| self.hit_point_in(p, region))
    }

    fn is_pressed_region(&self, region: HitRegion) -> bool {
        if !self.interaction_enabled {
            return false;
        }
        self.input.mouse_down
            && !self.input.touch_is_scrolling
            && self.input.active_slider.is_none()
            && !self.input.active_scrollbar
            && self
                .input
                .pressed_pos
                .is_some_and(|p| self.hit_point_in(p, region))
            && self.is_hovered_region(region)
    }

    fn was_clicked_region(&mut self, region: HitRegion) -> bool {
        if !self.interaction_enabled {
            return false;
        }
        let hit = self
            .input
            .click_pos
            .is_some_and(|p| self.hit_point_in(p, region))
            && self
                .input
                .pressed_pos
                .is_some_and(|p| self.hit_point_in(p, region));
        if hit {
            // Consume the click immediately so a single click can never activate two widgets
            // in the same frame (e.g., opening a right-side picker drawer and immediately
            // selecting an option or dismissing it).
            self.input.click_pos = None;
            self.input.pressed_pos = None;
            self.input.just_pressed_pos = None;
            self.needs_followup_redraw = true;
        }
        hit
    }

    fn was_just_pressed(&self, rect: Rect) -> bool {
        if !self.interaction_enabled {
            return false;
        }
        self.input
            .just_pressed_pos
            .is_some_and(|p| self.hit_point_in(p, HitRegion::Rect(rect)))
    }

    fn is_hovered(&self, rect: Rect) -> bool {
        self.is_hovered_region(HitRegion::Rect(rect))
    }

    fn is_pressed(&self, rect: Rect) -> bool {
        self.is_pressed_region(HitRegion::Rect(rect))
    }

    fn was_clicked(&mut self, rect: Rect) -> bool {
        self.was_clicked_region(HitRegion::Rect(rect))
    }

    /// Computes the horizontal band `(x, w, feather_l, feather_r)` for PS Vita glass bars so
    /// sub-page bands taper smoothly to 0 before reaching the 3D perspective parent menu on the left.
    fn vita_band_span(row: Rect, left_inset: f32) -> (f32, f32, f32, f32) {
        let bx = (row.x + left_inset - 96.0).max(row.x + 12.0);
        let bw = (row.right() - bx - 18.0).max(120.0);
        let fl = if left_inset > 120.0 { 0.16 } else { 0.09 };
        let fr = 0.06;
        (bx, bw, fl, fr)
    }

    /// Iconic PS Vita feathered translucent glossy glass band for clickable nav & selector rows.
    fn vita_nav_band_sheen(&mut self, rect: Rect, left_inset: f32) {
        let (bx, bw, fl, fr) = Self::vita_band_span(rect, left_inset);
        // Delicate translucent mint-white top edge hairline (feathered on left & right)
        self.feather_bar(
            Rect::new(bx, rect.y, bw, 1.0),
            UiColor::rgba(215, 255, 220, 0.24),
            UiColor::rgba(215, 255, 220, 0.24),
            fl,
            fr,
        );
        // Soft glossy top-half Venetian glass reflection sheen
        self.feather_bar(
            Rect::new(bx, rect.y + 1.0, bw, rect.h * 0.42),
            UiColor::rgba(210, 255, 215, 0.115),
            UiColor::rgba(210, 255, 215, 0.0),
            fl,
            fr,
        );
        // Subtle lower emerald depth gradient
        self.feather_bar(
            Rect::new(bx, rect.y + rect.h * 0.56, bw, rect.h * 0.43),
            UiColor::rgba(0, 48, 8, 0.0),
            UiColor::rgba(0, 48, 8, 0.095),
            fl,
            fr,
        );
        // Subtle bottom etched hairline
        self.feather_bar(
            Rect::new(bx, rect.bottom() - 1.0, bw, 1.0),
            UiColor::rgba(0, 56, 10, 0.20),
            UiColor::rgba(0, 56, 10, 0.20),
            fl,
            fr,
        );
    }

    /// Translucent glossy highlight strip matching the active/hovered PS Vita list row sheen.
    fn vita_row_highlight(&mut self, rect: Rect, left_inset: f32, pressed: bool) {
        let (bx, bw, fl, fr) = Self::vita_band_span(rect, left_inset);
        let top_a = if pressed { 0.36 } else { 0.24 };
        let bot_a = if pressed { 0.15 } else { 0.08 };
        self.feather_bar(
            Rect::new(bx, rect.y, bw, rect.h),
            UiColor::rgba(235, 255, 238, top_a),
            UiColor::rgba(175, 255, 188, bot_a),
            fl,
            fr,
        );
        self.feather_bar(
            Rect::new(bx, rect.y, bw, 1.3),
            UiColor::rgba(255, 255, 255, if pressed { 0.78 } else { 0.60 }),
            UiColor::rgba(255, 255, 255, if pressed { 0.78 } else { 0.60 }),
            fl,
            fr,
        );
        self.feather_bar(
            Rect::new(bx, rect.y + 1.2, bw, rect.h * 0.45),
            UiColor::rgba(255, 255, 255, if pressed { 0.22 } else { 0.14 }),
            UiColor::rgba(255, 255, 255, 0.0),
            fl,
            fr,
        );
        self.feather_bar(
            Rect::new(bx, rect.bottom() - 1.5, bw, 1.0),
            UiColor::rgba(225, 255, 230, 0.42),
            UiColor::rgba(225, 255, 230, 0.42),
            fl,
            fr,
        );
    }

    /// Iconic PS Vita 3D beveled glossy square checkbox (`✓`, 1:1 HENkaku Settings match).
    fn vita_checkbox_visual(&mut self, rect: Rect, checked: bool, hovered: bool) {
        if checked {
            // Crisp dark-emerald recessed outer pocket bezel
            self.rect_solid(rect.expand(1.2, 1.2), UiColor::rgba(2, 46, 10, 0.72), 7.5);
            // Authentic Vita sage-silver to pearl-mint metallic vertical gradient so white ✓ pops!
            self.rect_grad(
                rect,
                UiColor::rgb(112, 152, 114),
                UiColor::rgb(220, 242, 222),
                UiColor::rgba(238, 255, 240, 0.55),
                6.5,
                1.0,
            );
            // Recessed inner top lip shadow
            self.rect_grad(
                Rect::new(rect.x + 1.2, rect.y + 1.2, rect.w - 2.4, rect.h * 0.34),
                UiColor::rgba(0, 44, 10, 0.46),
                UiColor::rgba(0, 44, 10, 0.0),
                UiColor::rgba(0, 0, 0, 0.0),
                5.5,
                0.0,
            );
            // Bold white checkmark extending cleanly past top-right corner with crisp drop shadow
            let check_rect = Rect::new(rect.x - 2.0, rect.y - 6.5, rect.w + 9.5, rect.h + 7.5);
            self.push_primitive(
                check_rect,
                UiColor::rgb(255, 255, 255),
                UiColor::rgb(238, 252, 240),
                UiColor::rgba(2, 48, 10, 0.78),
                0.0,
                0.0,
                0.0,
                SHAPE_CHECKMARK,
            );
        } else {
            self.rect_grad(
                rect,
                UiColor::rgba(4, 62, 14, if hovered { 0.40 } else { 0.52 }),
                UiColor::rgba(24, 134, 38, if hovered { 0.50 } else { 0.36 }),
                UiColor::rgba(205, 255, 212, if hovered { 0.88 } else { 0.70 }),
                6.5,
                1.5,
            );
            self.rect_grad(
                Rect::new(rect.x + 1.5, rect.y + 1.5, rect.w - 3.0, rect.h * 0.32),
                UiColor::rgba(0, 42, 8, 0.36),
                UiColor::rgba(0, 42, 8, 0.0),
                UiColor::rgba(0, 0, 0, 0.0),
                5.0,
                0.0,
            );
        }
    }

    /// Minimal crisp PS Vita circular icon medallion for Settings rows.
    fn vita_row_icon(&mut self, cx: f32, cy: f32, kind: RowIconKind, alpha: f32) {
        let r = 13.0;
        let badge = Rect::new(cx - r, cy - r, r * 2.0, r * 2.0);
        if matches!(kind, RowIconKind::Developer) {
            // Iconic PS Vita Settings circular white medallion with 45° NE diagonal wrench cutout!
            self.push_primitive(
                badge,
                UiColor::rgba(252, 255, 252, 0.96 * alpha),
                UiColor::rgba(218, 244, 222, 0.94 * alpha),
                UiColor::rgba(0, 46, 8, 0.45 * alpha),
                0.0,
                0.0,
                0.0,
                SHAPE_WRENCH_MEDALLION,
            );
            return;
        }
        self.rect_glow(
            Rect::new(badge.x, badge.y + 1.0, badge.w, badge.h),
            UiColor::rgba(0, 46, 8, 0.32 * alpha),
            r,
            2.5,
        );
        self.rect_grad(
            badge,
            UiColor::rgba(250, 255, 250, 0.96 * alpha),
            UiColor::rgba(204, 240, 210, 0.92 * alpha),
            UiColor::rgba(255, 255, 255, 0.65 * alpha),
            r,
            0.8,
        );
        let ink = UiColor::rgba(10, 114, 26, alpha);
        match kind {
            RowIconKind::Theme => {
                self.rect_solid(Rect::new(cx - 7.0, cy - 4.5, 14.0, 2.5), ink, 1.2);
                self.rect_solid(Rect::new(cx - 5.5, cy - 0.5, 12.5, 2.5), ink, 1.2);
                self.rect_solid(Rect::new(cx - 7.0, cy + 3.5, 11.0, 2.5), ink, 1.2);
            }
            RowIconKind::Grid => {
                for dx in [-3.4_f32, 3.4] {
                    self.rect_solid(Rect::new(cx + dx - 1.8, cy - 6.8, 3.6, 3.6), ink, 1.8);
                    self.rect_solid(Rect::new(cx + dx - 1.8, cy + 3.2, 3.6, 3.6), ink, 1.8);
                }
                for dx in [-6.4_f32, 0.0, 6.4] {
                    self.rect_solid(Rect::new(cx + dx - 1.8, cy - 1.8, 3.6, 3.6), ink, 1.8);
                }
            }
            RowIconKind::MotionAudio => {
                self.rect_solid(Rect::new(cx - 6.5, cy - 2.0, 3.0, 7.5), ink, 1.5);
                self.rect_solid(Rect::new(cx - 1.5, cy - 6.5, 3.0, 12.0), ink, 1.5);
                self.rect_solid(Rect::new(cx + 3.5, cy - 4.0, 3.0, 9.5), ink, 1.5);
            }
            RowIconKind::Language => {
                self.rect_grad(
                    Rect::new(cx - 7.0, cy - 7.0, 14.0, 14.0),
                    UiColor::rgba(0, 0, 0, 0.0),
                    UiColor::rgba(0, 0, 0, 0.0),
                    ink,
                    7.0,
                    1.8,
                );
                self.rect_solid(Rect::new(cx - 6.5, cy - 0.9, 13.0, 1.8), ink, 0.5);
                self.rect_solid(Rect::new(cx - 0.9, cy - 6.5, 1.8, 13.0), ink, 0.5);
            }
            RowIconKind::Developer => {}
            RowIconKind::Sliders => {
                for (dy, kx) in [(-5.0_f32, -2.5_f32), (0.0, 3.0), (5.0, -1.0)] {
                    self.rect_solid(Rect::new(cx - 7.0, cy + dy - 0.8, 14.0, 1.6), ink, 0.8);
                    self.rect_solid(Rect::new(cx + kx - 2.0, cy + dy - 2.0, 4.0, 4.0), ink, 2.0);
                }
            }
        }
    }
}

const INITIAL_RECT_CAPACITY: usize = 384;

/// Persistent interaction state and reusable draw lists, independent of the window and GPU.
struct SettingsView {
    input: UiInputState,
    page: SettingsPage,
    dev_category: DevCategory,
    active_picker: Option<ActivePicker>,
    rects: Vec<UiRectInstance>,
    texts: Vec<UiTextCmd>,
    parent_rects: Vec<UiRectInstance>,
    parent_texts: Vec<UiTextCmd>,
}

impl SettingsView {
    fn new(page: SettingsPage) -> Self {
        Self {
            input: UiInputState::default(),
            page,
            dev_category: DevCategory::Physics,
            active_picker: None,
            rects: Vec::with_capacity(INITIAL_RECT_CAPACITY),
            texts: Vec::with_capacity(160),
            parent_rects: Vec::with_capacity(96),
            parent_texts: Vec::with_capacity(32),
        }
    }

    fn go_back(&mut self) -> bool {
        if self.active_picker.take().is_some() {
            self.input.reset_picker_scroll();
        } else if self.page != SettingsPage::Root {
            self.page = SettingsPage::Root;
            self.input.reset_scroll();
        } else {
            return false;
        }
        true
    }
}

/// On-demand Standalone PlayStation Vita-style Settings Window rendered with zero external UI
/// dependencies directly on our shared `Arc<wgpu::Device>`, `Arc<wgpu::Queue>`, and `glyphon`.
/// Matches original PS Vita Settings 1:1: OLED emerald glass gradient, translucent toolbox
/// watermark, true 3D perspective-rotated parent menu receding along the left edge, exact compact
/// bottom-left Back corner dome (emerald resting / obsidian-black pressed), iconic Vita beveled
/// square checkboxes, right-side dark matte picker drawers, and EN / Czech (`Čeština`) i18n.
pub struct SettingsWindow {
    surface: Surface<'static>,
    surface_config: SurfaceConfiguration,
    gpu_ui: SettingsUiGpu,
    view: SettingsView,
    last_title_lang: ResolvedLanguage,
    pub floating_above_launcher: bool,
    // Keep `window` last so `surface` drops before `window`.
    pub window: Arc<Window>,
}

impl SettingsWindow {
    pub fn open(
        event_loop: &ActiveEventLoop,
        gpu: &GpuContext,
        l10n: L10n,
        floating_above_launcher: bool,
    ) -> Result<Self, RendererError> {
        let attrs = WindowAttributes::default()
            .with_title(l10n.settings_window_title())
            .with_inner_size(LogicalSize::new(820.0, 520.0))
            .with_min_inner_size(LogicalSize::new(680.0, 460.0))
            .with_resizable(true)
            .with_visible(true);
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| RendererError::Export(e.to_string()))?,
        );

        let size = window.inner_size();
        let surface = gpu.instance.create_surface(window.clone())?;
        let surface_config =
            gpu.configure_surface(&surface, size.width, size.height, false, true)?;
        let gpu_ui = SettingsUiGpu::new(gpu, surface_config.format);

        Ok(Self {
            surface,
            surface_config,
            gpu_ui,
            view: SettingsView::new(SettingsPage::Root),
            last_title_lang: l10n.lang,
            floating_above_launcher,
            window,
        })
    }

    pub fn resize(&mut self, gpu: &GpuContext, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.surface_config.width = width;
        self.surface_config.height = height;
        self.surface.configure(&gpu.device, &self.surface_config);
    }

    pub(crate) fn shortcuts(&mut self) -> &mut ShortcutEditor {
        &mut self.view.input.shortcuts
    }

    pub(crate) fn login_failed(&mut self) {
        self.view.input.login_failed = true;
        self.window.request_redraw();
    }

    /// Processes `winit` mouse, trackpad, direct touch, and keyboard events in logical points (`pt`).
    pub fn handle_window_event(&mut self, event: &WindowEvent) -> bool {
        let sf = self.window.scale_factor().max(1.0) as f32;
        let width_pt = self.surface_config.width as f32 / sf;
        let picker_open = self.view.active_picker.is_some();
        let input = &mut self.view.input;
        if matches!(event, WindowEvent::MouseInput { state: ElementState::Pressed, .. }
            | WindowEvent::Touch(winit::event::Touch { phase: TouchPhase::Started, .. })) {
            input.shortcuts.recording = None;
        }
        let picker_left_x = width_pt - PICKER_WIDTH;
        let mut redraw = false;

        match event {
            WindowEvent::CursorMoved { position, .. } => {
                input.pointer_pos = Some([position.x as f32 / sf, position.y as f32 / sf]);
                redraw = true;
            }
            WindowEvent::CursorLeft { .. } => {
                input.pointer_pos = None;
                redraw = true;
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                match state {
                    ElementState::Pressed => {
                        input.mouse_down = true;
                        input.just_pressed_pos = input.pointer_pos;
                        input.pressed_pos = input.pointer_pos;
                    }
                    ElementState::Released => {
                        input.mouse_down = false;
                        if input.active_slider.is_none() && !input.active_scrollbar {
                            input.click_pos = input.pointer_pos;
                        }
                    }
                }
                redraw = true;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy_pt = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y * 38.0,
                    MouseScrollDelta::PixelDelta(pos) => pos.y as f32 / sf,
                };
                if dy_pt.abs() > 0.01 {
                    if picker_open {
                        input.picker_scroll_y =
                            (input.picker_scroll_y - dy_pt).clamp(0.0, input.picker_max_scroll);
                    } else {
                        input.scroll_y = (input.scroll_y - dy_pt).clamp(0.0, input.max_scroll);
                    }
                    redraw = true;
                }
            }
            WindowEvent::Touch(touch) => {
                let pt = [touch.location.x as f32 / sf, touch.location.y as f32 / sf];
                match touch.phase {
                    TouchPhase::Started => {
                        if input.touch_id.is_none() {
                            let over_picker = picker_open && pt[0] >= picker_left_x;
                            input.touch_id = Some(touch.id);
                            input.touch_start_pos = pt;
                            input.touch_scrolling_picker = over_picker;
                            input.touch_start_scroll_y = if over_picker {
                                input.picker_scroll_y
                            } else {
                                input.scroll_y
                            };
                            input.touch_is_scrolling = false;
                            input.pointer_pos = Some(pt);
                            input.mouse_down = true;
                            input.just_pressed_pos = Some(pt);
                            input.pressed_pos = Some(pt);
                            redraw = true;
                        }
                    }
                    TouchPhase::Moved => {
                        if input.touch_id == Some(touch.id) {
                            input.pointer_pos = Some(pt);
                            let dy = pt[1] - input.touch_start_pos[1];
                            let dx = pt[0] - input.touch_start_pos[0];
                            if input.active_slider.is_none()
                                && !input.active_scrollbar
                                && !input.touch_is_scrolling
                                && dy.abs() > TOUCH_SCROLL_SLOP_PT
                                && dy.abs() > dx.abs()
                            {
                                input.touch_is_scrolling = true;
                                input.pressed_pos = None;
                            }
                            if input.touch_is_scrolling {
                                if input.touch_scrolling_picker {
                                    input.picker_scroll_y = (input.touch_start_scroll_y - dy)
                                        .clamp(0.0, input.picker_max_scroll);
                                } else if !picker_open {
                                    input.scroll_y = (input.touch_start_scroll_y - dy)
                                        .clamp(0.0, input.max_scroll);
                                }
                            }
                            redraw = true;
                        }
                    }
                    TouchPhase::Ended => {
                        if input.touch_id == Some(touch.id) {
                            input.pointer_pos = Some(pt);
                            input.mouse_down = false;
                            if !input.touch_is_scrolling
                                && input.active_slider.is_none()
                                && !input.active_scrollbar
                            {
                                input.click_pos = Some(pt);
                            }
                            input.touch_id = None;
                            input.touch_is_scrolling = false;
                            redraw = true;
                        }
                    }
                    TouchPhase::Cancelled => {
                        if input.touch_id == Some(touch.id) {
                            input.touch_id = None;
                            input.touch_is_scrolling = false;
                            input.mouse_down = false;
                            input.pressed_pos = None;
                            input.active_slider = None;
                            input.active_scrollbar = false;
                            redraw = true;
                        }
                    }
                }
            }
            WindowEvent::ModifiersChanged(mods) => input.shortcuts.modifiers = mods.state(),
            WindowEvent::Focused(false) => {
                input.shortcuts.recording = None;
                input.shortcuts.modifiers = winit::keyboard::ModifiersState::empty();
                redraw = true;
            }
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. }
                if event.state == ElementState::Pressed && !event.repeat => {
                if input.shortcuts.recording.is_some() {
                    if let PhysicalKey::Code(code) = event.physical_key {
                        input.shortcuts.press(code);
                    }
                    self.window.request_redraw();
                    return true;
                }
                match event.logical_key {
                    Key::Named(NamedKey::Escape) => {
                        input.escape_pressed = true;
                        redraw = true;
                    }
                    Key::Named(NamedKey::Backspace) => {
                        input.back_pressed = true;
                        redraw = true;
                    }
                    _ => {}
                }
            }
            WindowEvent::ScaleFactorChanged { .. } | WindowEvent::Focused(_) => {
                redraw = true;
            }
            _ => {}
        }

        if redraw {
            self.window.request_redraw();
        }
        redraw
    }

    /// Renders one frame of the 1:1 PS Vita Settings UI, mutating `settings` live.
    pub fn render(
        &mut self,
        gpu: &GpuContext,
        settings: &mut VitaSettings,
        themes: &ThemeRegistry,
    ) -> (bool, Vec<SettingsCommand>) {
        if std::mem::take(&mut self.view.input.escape_pressed) && !self.view.go_back() {
            return (false, vec![SettingsCommand::Close]);
        }
        if std::mem::take(&mut self.view.input.back_pressed) {
            self.view.go_back();
        }

        let before = settings.clone();
        let l10n = L10n::new(settings.language);
        if l10n.lang != self.last_title_lang {
            self.last_title_lang = l10n.lang;
            self.window.set_title(l10n.settings_window_title());
        }

        let scale_factor = self.window.scale_factor().max(1.0) as f32;
        let width_pt = self.surface_config.width as f32 / scale_factor;
        let height_pt = self.surface_config.height as f32 / scale_factor;
        let is_srgb = self.surface_config.format.is_srgb();

        let frame_out = self.view.build(
            settings,
            themes,
            [width_pt, height_pt],
            scale_factor,
            is_srgb,
        );
        self.view.input.end_frame();
        settings.clamp_in_place();
        let changed = *settings != before;

        let frame = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(f) | CurrentSurfaceTexture::Suboptimal(f) => f,
            CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                self.surface.configure(&gpu.device, &self.surface_config);
                self.window.request_redraw();
                return (changed, frame_out.commands);
            }
            CurrentSurfaceTexture::Timeout
            | CurrentSurfaceTexture::Occluded
            | CurrentSurfaceTexture::Validation => {
                return (changed, frame_out.commands);
            }
        };

        let view = frame.texture.create_view(&TextureViewDescriptor::default());
        self.gpu_ui.render_to_view(
            gpu,
            &view,
            [self.surface_config.width, self.surface_config.height],
            scale_factor,
            &self.view,
            &frame_out,
        );
        gpu.queue.present(frame);

        if frame_out.needs_followup_redraw || changed {
            self.window.request_redraw();
        }
        (changed, frame_out.commands)
    }
}

struct FrameBuildOutput {
    commands: Vec<SettingsCommand>,
    bg_rect_count: usize,
    has_parent_plane: bool,
    needs_followup_redraw: bool,
}

impl SettingsView {
    fn build(
        &mut self,
        settings: &mut VitaSettings,
        themes: &ThemeRegistry,
        [width_pt, height_pt]: [f32; 2],
        scale_factor: f32,
        surface_is_srgb: bool,
    ) -> FrameBuildOutput {
        let Self {
            input,
            page,
            dev_category,
            active_picker,
            rects,
            texts,
            parent_rects,
            parent_texts,
        } = self;
        let mut commands = Vec::new();
        let l10n = L10n::new(settings.language);
        if !settings.developer_mode_enabled && *page == SettingsPage::Developer {
            *page = SettingsPage::Root;
            *active_picker = None;
            input.reset_scroll();
        }

        let picker_was_open = active_picker.is_some();
        let back_region = back_button_region(width_pt, height_pt);
        let peek_rect = parent_peek_rect(width_pt, height_pt);
        let mut back_navigated_this_frame = false;

        // Higher-Z-index sub-page navigation controls (Back corner orb > 3D parent menu peek)
        // claim clicks BEFORE the scrollable settings list is evaluated or painted, so clicking
        // Back never activates a setting row behind it and never flashes a stale 1-frame header.
        if *page != SettingsPage::Root
            && !picker_was_open
            && !input.touch_is_scrolling
            && input.active_slider.is_none()
            && !input.active_scrollbar
        {
            let clicked_back = input.click_pos.is_some_and(|p| back_region.contains(p))
                && input.pressed_pos.is_some_and(|p| back_region.contains(p));
            let clicked_peek = !clicked_back
                && input
                    .click_pos
                    .is_some_and(|p| peek_rect.contains(p) && !back_region.contains(p))
                && input
                    .pressed_pos
                    .is_some_and(|p| peek_rect.contains(p) && !back_region.contains(p));
            if clicked_back || clicked_peek {
                *page = SettingsPage::Root;
                *active_picker = None;
                input.click_pos = None;
                input.pressed_pos = None;
                input.just_pressed_pos = None;
                input.reset_scroll();
                back_navigated_this_frame = true;
            }
        }

        let is_subpage = *page != SettingsPage::Root;

        // ── Build offscreen parent Root screen (for true 3D perspective left depth plane) ──
        parent_rects.clear();
        parent_texts.clear();
        if is_subpage {
            build_parent_root_plane_geometry(
                parent_rects,
                parent_texts,
                settings,
                l10n,
                width_pt,
                height_pt,
                scale_factor,
                surface_is_srgb,
            );
        }

        let mut ui = UiPainter::new(
            rects,
            texts,
            input,
            width_pt,
            height_pt,
            scale_factor,
            surface_is_srgb,
        );
        ui.needs_followup_redraw = back_navigated_this_frame;

        // ── 1. Iconic PS Vita Emerald-Green Glass Backdrop (3-stop OLED curve) ────
        let band1_y = height_pt * 0.58;
        let band2_y = height_pt * 0.86;
        ui.rect_grad(
            Rect::new(0.0, 0.0, width_pt, band1_y + 2.0),
            UiColor::rgb(5, 118, 10),
            UiColor::rgb(18, 152, 20),
            UiColor::rgba(0, 0, 0, 0.0),
            0.0,
            0.0,
        );
        ui.rect_grad(
            Rect::new(0.0, band1_y, width_pt, (band2_y - band1_y).max(1.0) + 2.0),
            UiColor::rgb(18, 152, 20),
            UiColor::rgb(32, 244, 38),
            UiColor::rgba(0, 0, 0, 0.0),
            0.0,
            0.0,
        );
        ui.rect_grad(
            Rect::new(0.0, band2_y, width_pt, (height_pt - band2_y).max(1.0)),
            UiColor::rgb(32, 244, 38),
            UiColor::rgb(20, 218, 30),
            UiColor::rgba(0, 0, 0, 0.0),
            0.0,
            0.0,
        );
        ui.rect_grad(
            Rect::new(0.0, 0.0, width_pt, HEADER_HEIGHT),
            UiColor::rgba(0, 40, 6, 0.16),
            UiColor::rgba(0, 40, 6, 0.0),
            UiColor::rgba(0, 0, 0, 0.0),
            0.0,
            0.0,
        );

        // Iconic Giant Translucent Matte PS Vita Toolbox Watermark (lower-right)
        let wm_w = (width_pt * 0.48).clamp(270.0, 450.0);
        let wm_h = (height_pt * 0.62).clamp(250.0, 400.0);
        let wm_rect = Rect::new(width_pt - wm_w * 0.85, height_pt - wm_h * 0.84, wm_w, wm_h);
        ui.push_primitive(
            wm_rect,
            UiColor::rgba(165, 255, 170, 0.088),
            UiColor::rgba(155, 255, 160, 0.072),
            UiColor::rgba(0, 0, 0, 0.0),
            0.0,
            0.0,
            0.0,
            SHAPE_TOOLBOX,
        );

        // Everything emitted up to here draws BEFORE the 3D perspective parent plane!
        let bg_rect_count = ui.rects.len();

        // When the right-side dark picker drawer is open, clip main page text/interactions cleanly
        // to `[0 .. width_pt - PICKER_WIDTH]` so the opaque dark drawer sits cleanly on top!
        let page_clip_w = if picker_was_open {
            (width_pt - PICKER_WIDTH).max(120.0)
        } else {
            width_pt
        };
        ui.interaction_enabled = !picker_was_open;

        // ── 2. Centered White PS Vita Header Bar ──────────────────────────────────
        ui.push_clip(Rect::new(0.0, 0.0, page_clip_w, height_pt));
        let header_title = match *page {
            SettingsPage::Root => l10n.settings_window_title(),
            SettingsPage::ThemeAndDisplay => l10n.sidebar_appearance(),
            SettingsPage::GridDensity => l10n.sidebar_grid_density(),
            SettingsPage::MotionAndAudio => l10n.sidebar_experience(),
            SettingsPage::LanguageAndSystem => l10n.sidebar_general(),
            SettingsPage::Developer => l10n.sidebar_developer(),
        };
        ui.label(
            header_title,
            Rect::new(16.0, 0.0, width_pt - 32.0, HEADER_HEIGHT),
            24.0,
            false,
            TextAlign::Center,
            UiColor::rgb(255, 255, 255),
        );
        // Whisper-faint horizontally feathered header separation (never stacks harshly onto row 0)
        ui.feather_bar(
            Rect::new(64.0, HEADER_HEIGHT - 1.0, (width_pt - 128.0).max(80.0), 1.0),
            UiColor::rgba(210, 255, 215, 0.13),
            UiColor::rgba(210, 255, 215, 0.13),
            0.24,
            0.24,
        );

        // ── 3. Full-Width Scrollable PS Vita List Area ────────────────────────────
        // The Back corner dome and 3D parent menu peek sit on a higher Z-layer than the
        // scrollable settings rows, so they occlude hover/press/click on any overlapping row.
        if is_subpage {
            ui.push_occluder(back_region);
            ui.push_occluder(HitRegion::Rect(peek_rect));
        }

        let scroll_view = Rect::new(
            0.0,
            HEADER_HEIGHT,
            page_clip_w,
            (height_pt - HEADER_HEIGHT).max(80.0),
        );
        ui.push_clip(scroll_view);

        let start_y = scroll_view.y + 4.0 - ui.input.scroll_y;
        let mut rows = pages::PageRows::new(&mut ui, active_picker, width_pt, start_y, is_subpage);
        match *page {
            SettingsPage::Root => rows.root(settings, themes, l10n, page),
            SettingsPage::ThemeAndDisplay => rows.appearance(settings, themes, l10n),
            SettingsPage::GridDensity => rows.grid(settings, l10n),
            SettingsPage::MotionAndAudio => rows.motion_audio(settings, l10n, &mut commands),
            SettingsPage::LanguageAndSystem => rows.language_system(settings, l10n, &mut commands),
            SettingsPage::Developer => rows.developer(settings, l10n, *dev_category),
        }

        let content_h = (rows.y - start_y) + 28.0;
        let max_scroll = (content_h - scroll_view.h).max(0.0);
        ui.input.max_scroll = max_scroll;
        ui.input.scroll_y = ui.input.scroll_y.clamp(0.0, max_scroll);

        // Thin right-edge PS Vita scrollbar thumb (hidden under drawer if picker open)
        if max_scroll > 0.5 && !picker_was_open {
            let track_r = Rect::new(
                width_pt - SCROLLBAR_WIDTH - 6.0,
                scroll_view.y + 8.0,
                SCROLLBAR_WIDTH,
                (scroll_view.h - 16.0).max(24.0),
            );
            ui.rect_solid(
                track_r,
                UiColor::rgba(0, 48, 12, 0.22),
                SCROLLBAR_WIDTH * 0.5,
            );

            let ratio = (scroll_view.h / content_h).clamp(0.12, 1.0);
            let thumb_h = (track_r.h * ratio).max(32.0);
            let scroll_t = ui.input.scroll_y / max_scroll;
            let thumb_y = track_r.y + (track_r.h - thumb_h) * scroll_t;
            let thumb_r = Rect::new(track_r.x, thumb_y, track_r.w, thumb_h);
            let sb_hit = track_r.expand(8.0, 0.0);

            if ui.was_just_pressed(sb_hit)
                && let Some(p) = ui.input.just_pressed_pos
            {
                ui.input.active_scrollbar = true;
                ui.input.scrollbar_grab_offset_y = if thumb_r.contains(p) {
                    p[1] - thumb_r.y
                } else {
                    thumb_h * 0.5
                };
            }
            if ui.input.active_scrollbar
                && let Some(p) = ui.input.pointer_pos
            {
                let usable = (track_r.h - thumb_h).max(1.0);
                let frac = ((p[1] - track_r.y - ui.input.scrollbar_grab_offset_y) / usable)
                    .clamp(0.0, 1.0);
                ui.input.scroll_y = frac * max_scroll;
                ui.needs_followup_redraw = true;
            }

            let sb_col = if ui.input.active_scrollbar || ui.is_hovered(sb_hit) {
                UiColor::rgba(255, 255, 255, 0.92)
            } else {
                UiColor::rgba(225, 255, 230, 0.72)
            };
            ui.rect_solid(thumb_r, sb_col, SCROLLBAR_WIDTH * 0.5);
        }

        ui.pop_clip(); // pop scroll_view
        ui.clear_occluders();

        // ── 4. Exact PS Vita Bottom-Left Corner Back Dome (`↩`) ──────────────────
        // Resting: soft luminous jelly emerald glass dome (NO harsh white ring stroke — 1:1 HENkaku).
        // Pressed: glossy obsidian-charcoal black glass dome (matches Vita hardware close-up photos!).
        // Drawn AFTER the scrollable list so it always renders above rows & highlights.
        if is_subpage {
            let orb_rect = back_orb_rect(height_pt);
            let hovered = ui.is_hovered_region(back_region);
            let pressed = ui.is_pressed_region(back_region);

            // Soft ambient emerald grounding glow under the corner dome
            ui.rect_glow(
                orb_rect,
                UiColor::rgba(0, 62, 10, 0.30),
                BACK_ORB_DIAMETER * 0.5,
                8.0,
            );

            if pressed {
                // Exact glossy obsidian-charcoal pressed Back orb (matches hardware close-up photos)
                ui.push_raw_primitive(
                    orb_rect,
                    UiColor::rgb(78, 84, 88),
                    UiColor::rgb(10, 12, 15),
                    UiColor::rgba(210, 216, 224, 0.38),
                    [0.0, 0.42, 0.0, SHAPE_BACK_ORB],
                );
            } else {
                // Juicy luminous emerald jelly dome with curved upper specular highlight (no white ring!)
                ui.push_raw_primitive(
                    orb_rect,
                    if hovered {
                        UiColor::rgba(92, 244, 106, 0.96)
                    } else {
                        UiColor::rgba(74, 236, 88, 0.95)
                    },
                    UiColor::rgba(12, 174, 30, 0.94),
                    UiColor::rgba(165, 255, 172, 0.22),
                    [0.0, 0.24, 0.0, SHAPE_BACK_ORB],
                );
            }

            // Bold crisp white curved return arrow (`↩`) centered inside the corner dome
            let arrow_r = Rect::new(12.0, height_pt - 50.0, 34.0, 34.0);
            ui.push_primitive(
                arrow_r,
                UiColor::rgb(255, 255, 255),
                UiColor::rgb(238, 252, 240),
                UiColor::rgba(0, 42, 8, if pressed { 0.72 } else { 0.42 }),
                0.0,
                0.0,
                0.0,
                SHAPE_BACK_ARROW,
            );
        }

        ui.pop_clip(); // pop page_clip_w

        // ── 5. Authentic PS Vita Dark Matte Right-Side Picker Drawer ──────────────
        if let Some(picker) = *active_picker {
            if !picker_was_open {
                // Retroactively clip background page text emitted earlier in this opening frame
                // so labels never draw over the newly opened opaque dark drawer!
                let clip_w = (width_pt - PICKER_WIDTH).max(120.0);
                let clip_rect = Rect::new(0.0, 0.0, clip_w, height_pt);
                for t in ui.texts.iter_mut() {
                    t.clip_pt = t.clip_pt.intersect(clip_rect);
                }
                ui.texts.retain(|t| t.clip_pt.w > 0.5 && t.clip_pt.h > 0.5);
            }
            // Only enable drawer click/hover interactions once the drawer was already open before
            // this frame, guaranteeing the opening click can never immediately select or close it.
            ui.interaction_enabled = picker_was_open;
            render_vita_right_picker_drawer(
                &mut ui,
                picker,
                width_pt,
                height_pt,
                settings,
                themes,
                l10n,
                dev_category,
                active_picker,
            );
        }

        FrameBuildOutput {
            commands,
            bg_rect_count,
            has_parent_plane: is_subpage,
            needs_followup_redraw: ui.needs_followup_redraw,
        }
    }
}

/// Renders the parent Root Settings menu into transparent offscreen buffers so `ui_plane.wgsl`
/// projects it as a genuine 3D perspective-rotated plane along the left edge on sub-pages.
#[allow(clippy::too_many_arguments)]
fn build_parent_root_plane_geometry(
    parent_rects: &mut Vec<UiRectInstance>,
    parent_texts: &mut Vec<UiTextCmd>,
    settings: &VitaSettings,
    l10n: L10n,
    width_pt: f32,
    height_pt: f32,
    scale_factor: f32,
    surface_is_srgb: bool,
) {
    let mut dummy_input = UiInputState::default();
    let mut ui = UiPainter::new(
        parent_rects,
        parent_texts,
        &mut dummy_input,
        width_pt,
        height_pt,
        scale_factor,
        surface_is_srgb,
    );
    ui.interaction_enabled = false;

    let mut items: Vec<(RowIconKind, &str)> = vec![
        (RowIconKind::Theme, l10n.sidebar_appearance()),
        (RowIconKind::Grid, l10n.sidebar_grid_density()),
        (RowIconKind::MotionAudio, l10n.sidebar_experience()),
        (RowIconKind::Language, l10n.sidebar_general()),
        (RowIconKind::Developer, l10n.developer_mode_title()),
    ];
    if settings.developer_mode_enabled {
        items.push((RowIconKind::Sliders, l10n.sidebar_developer()));
    }

    let row_h = 56.0;
    let mut y = HEADER_HEIGHT + 28.0;
    let left_x = 12.0;
    for (icon, label) in items {
        ui.vita_row_icon(left_x + 14.0, y + row_h * 0.5, icon, 0.90);
        ui.draw_text(
            label,
            Rect::new(left_x + 38.0, y, width_pt * 0.50, row_h),
            TextOptions {
                size_pt: 16.0,
                bold: false,
                mono: false,
                align: TextAlign::Left,
                v_center: true,
                wrap: false,
                shadow: false,
                color: UiColor::rgb(236, 255, 240),
            },
        );
        // Subtle etched horizontal row lines that converge cleanly in true 3D perspective
        ui.rect_solid(
            Rect::new(0.0, y + row_h - 1.0, width_pt * 0.42, 1.0),
            UiColor::rgba(210, 255, 216, 0.22),
            0.0,
        );
        y += row_h;
    }
}

const fn dev_category_label(cat: DevCategory, l10n: L10n) -> &'static str {
    match cat {
        DevCategory::Layout => l10n.dev_cat_layout(),
        DevCategory::Wave => l10n.dev_cat_wave(),
        DevCategory::Motion => l10n.dev_cat_motion(),
        DevCategory::Physics => l10n.dev_cat_physics(),
        DevCategory::Optics => l10n.dev_cat_optics(),
    }
}

struct PickerOption {
    label: String,
    selected: bool,
    swatch: Option<([f32; 3], [f32; 3])>,
}

/// Authentic PS Vita dark matte charcoal right-side slide-out picker drawer
/// (exact match to Parental Controls / Wi-Fi Turbo `Power profile` screenshots!).
#[allow(clippy::too_many_arguments)]
fn render_vita_right_picker_drawer(
    ui: &mut UiPainter<'_>,
    picker: ActivePicker,
    width_pt: f32,
    height_pt: f32,
    settings: &mut VitaSettings,
    themes: &ThemeRegistry,
    l10n: L10n,
    dev_category: &mut DevCategory,
    active_picker: &mut Option<ActivePicker>,
) {
    let drawer_x = (width_pt - PICKER_WIDTH).max(140.0);
    let drawer_w = width_pt - drawer_x;
    let drawer = Rect::new(drawer_x, 0.0, drawer_w, height_pt);

    // Clicking anywhere on the green page outside the dark drawer dismisses it cleanly
    let outside = Rect::new(0.0, 0.0, drawer_x, height_pt);
    if ui.was_clicked(outside) {
        *active_picker = None;
        ui.input.reset_picker_scroll();
        return;
    }

    // Soft dark shadow cast by the drawer onto the green screen edge
    ui.rect_grad(
        Rect::new((drawer_x - 18.0).max(0.0), 0.0, 18.0, height_pt),
        UiColor::rgba(0, 14, 4, 0.0),
        UiColor::rgba(0, 14, 4, 0.0),
        UiColor::rgba(0, 0, 0, 0.0),
        0.0,
        0.0,
    );
    ui.rect_glow(drawer, UiColor::rgba(0, 0, 0, 0.45), 0.0, 10.0);

    // Matte dark slate-charcoal PS Vita picker surface (`#1E2228` → `#171A1F`)
    ui.rect_grad(
        drawer,
        UiColor::rgb(32, 36, 42),
        UiColor::rgb(22, 25, 30),
        UiColor::rgba(0, 0, 0, 0.0),
        0.0,
        0.0,
    );
    // Subtle left crisp bevel line
    ui.rect_solid(
        Rect::new(drawer_x, 0.0, 1.0, height_pt),
        UiColor::rgba(140, 154, 174, 0.22),
        0.0,
    );

    let options: Vec<PickerOption> = match picker {
        ActivePicker::WaveTheme => themes
            .all()
            .iter()
            .map(|t| PickerOption {
                label: t.display_name(l10n.lang).to_owned(),
                selected: settings.wave_theme_id == t.id,
                swatch: Some((t.top_color, t.bottom_color)),
            })
            .collect(),
        ActivePicker::GridPreset => GridPattern::ALL
            .iter()
            .copied()
            .map(|p| PickerOption {
                label: format!("{} ({})", l10n.grid_short_title(p), l10n.grid_short_sub(p)),
                selected: settings.grid_pattern == p,
                swatch: None,
            })
            .collect(),
        ActivePicker::GridRows => {
            let cur = settings.grid_spec().num_rows() as u8;
            (MIN_CUSTOM_GRID_ROWS..=MAX_CUSTOM_GRID_ROWS)
                .map(|n| PickerOption {
                    label: format!("{} {n}", l10n.grid_custom_rows()),
                    selected: n == cur,
                    swatch: None,
                })
                .collect()
        }
        ActivePicker::GridColumns => {
            let cur = settings.grid_spec().base_columns() as u8;
            (MIN_CUSTOM_GRID_COLUMNS..=MAX_CUSTOM_GRID_COLUMNS)
                .map(|n| PickerOption {
                    label: format!("{} {n}", l10n.grid_custom_columns()),
                    selected: n == cur,
                    swatch: None,
                })
                .collect()
        }
        ActivePicker::MotionFeel => {
            let cur = settings.active_motion_feel_preset();
            MotionFeelPreset::ALL
                .iter()
                .copied()
                .map(|p| PickerOption {
                    label: l10n.motion_feel_title(p).to_owned(),
                    selected: cur == Some(p),
                    swatch: None,
                })
                .collect()
        }
        ActivePicker::AudioSource => AudioSourceMode::ALL
            .iter()
            .copied()
            .map(|m| PickerOption {
                label: l10n.audio_source_label(m).to_owned(),
                selected: settings.audio_source == m,
                swatch: None,
            })
            .collect(),
        ActivePicker::Language => AppLanguage::ALL
            .iter()
            .copied()
            .map(|lang| PickerOption {
                label: lang.display_name(l10n.lang).to_owned(),
                selected: settings.language == lang,
                swatch: None,
            })
            .collect(),
        ActivePicker::DevCategory => DevCategory::ALL
            .iter()
            .copied()
            .map(|cat| PickerOption {
                label: dev_category_label(cat, l10n).to_owned(),
                selected: *dev_category == cat,
                swatch: None,
            })
            .collect(),
    };

    let item_h = 54.0;
    let total_h = options.len() as f32 * item_h;
    let max_scroll = (total_h - (height_pt - 32.0)).max(0.0);
    ui.input.picker_max_scroll = max_scroll;
    ui.input.picker_scroll_y = ui.input.picker_scroll_y.clamp(0.0, max_scroll);

    // Vertically center short lists inside the dark drawer just like PS Vita's Power profile popup!
    let base_y = if total_h < height_pt - 40.0 {
        (height_pt - total_h) * 0.5
    } else {
        16.0 - ui.input.picker_scroll_y
    };

    ui.push_clip(drawer);
    let mut chosen_idx: Option<usize> = None;

    for (idx, opt) in options.iter().enumerate() {
        let ry = base_y + idx as f32 * item_h;
        let row = Rect::new(drawer_x, ry, drawer_w, item_h);
        let hovered = ui.is_hovered(row);
        let pressed = ui.is_pressed(row);
        if ui.was_clicked(row) {
            chosen_idx = Some(idx);
        }

        // Authentic PS Vita subtle blue-silver horizontal highlight bar on hover (like `Level 11`!)
        if hovered || pressed {
            ui.rect_grad(
                row,
                UiColor::rgba(110, 152, 210, if pressed { 0.34 } else { 0.22 }),
                UiColor::rgba(75, 112, 168, if pressed { 0.16 } else { 0.08 }),
                UiColor::rgba(0, 0, 0, 0.0),
                0.0,
                0.0,
            );
            ui.rect_solid(
                Rect::new(drawer_x + 8.0, ry, drawer_w - 16.0, 1.0),
                UiColor::rgba(195, 224, 255, 0.42),
                0.0,
            );
            ui.rect_solid(
                Rect::new(drawer_x + 8.0, ry + item_h - 1.0, drawer_w - 16.0, 1.0),
                UiColor::rgba(165, 200, 245, 0.24),
                0.0,
            );
        }

        // Crisp pure-white Vita checkmark (`✓`) to the left of the active option (Screenshots #6 & #7)
        if opt.selected {
            let ck = Rect::new(drawer_x + 18.0, ry + (item_h - 19.0) * 0.5, 20.0, 19.0);
            ui.push_primitive(
                ck,
                UiColor::rgb(255, 255, 255),
                UiColor::rgb(232, 240, 248),
                UiColor::rgba(0, 0, 0, 0.45),
                0.0,
                0.0,
                0.0,
                SHAPE_CHECKMARK,
            );
        }

        let mut text_x = drawer_x + 48.0;
        if let Some((top_rgb, bot_rgb)) = opt.swatch {
            let sw = Rect::new(text_x, ry + (item_h - 18.0) * 0.5, 22.0, 18.0);
            ui.rect_grad(
                sw,
                UiColor::from_rgb_f32(top_rgb, 1.0),
                UiColor::from_rgb_f32(bot_rgb, 1.0),
                UiColor::rgba(255, 255, 255, 0.72),
                4.5,
                1.0,
            );
            text_x += 32.0;
        }

        ui.draw_text(
            &opt.label,
            Rect::new(
                text_x,
                ry,
                (drawer.right() - text_x - 16.0).max(60.0),
                item_h,
            ),
            TextOptions {
                size_pt: 16.5,
                bold: false,
                mono: false,
                align: TextAlign::Left,
                v_center: true,
                wrap: false,
                shadow: false,
                color: UiColor::rgb(255, 255, 255),
            },
        );
    }

    // Slim scrollbar inside the dark picker drawer when scrolling all 13 themes
    if max_scroll > 0.5 {
        let track_h = (height_pt - 24.0).max(24.0);
        let ratio = ((height_pt - 32.0) / total_h).clamp(0.15, 1.0);
        let thumb_h = (track_h * ratio).max(28.0);
        let frac = ui.input.picker_scroll_y / max_scroll;
        let thumb_y = 12.0 + (track_h - thumb_h) * frac;
        ui.rect_solid(
            Rect::new(drawer.right() - 8.0, thumb_y, 3.5, thumb_h),
            UiColor::rgba(220, 230, 245, 0.55),
            2.0,
        );
    }

    ui.pop_clip();

    if let Some(idx) = chosen_idx {
        match picker {
            ActivePicker::WaveTheme => {
                if let Some(theme) = themes.all().get(idx) {
                    settings.wave_theme_id.clone_from(&theme.id);
                    settings.hue_shift = 0.0;
                }
            }
            ActivePicker::GridPreset => {
                if let Some(&pat) = GridPattern::ALL.get(idx) {
                    settings.select_grid_preset(pat);
                }
            }
            ActivePicker::GridRows => {
                let next_rows = MIN_CUSTOM_GRID_ROWS.saturating_add(idx as u8);
                let cur_cols = settings.grid_spec().base_columns() as u8;
                settings.set_custom_grid_dimensions(next_rows, cur_cols);
            }
            ActivePicker::GridColumns => {
                let cur_rows = settings.grid_spec().num_rows() as u8;
                let next_cols = MIN_CUSTOM_GRID_COLUMNS.saturating_add(idx as u8);
                settings.set_custom_grid_dimensions(cur_rows, next_cols);
            }
            ActivePicker::MotionFeel => {
                if let Some(&preset) = MotionFeelPreset::ALL.get(idx) {
                    settings.apply_motion_feel_preset(preset);
                }
            }
            ActivePicker::AudioSource => {
                if let Some(&mode) = AudioSourceMode::ALL.get(idx) {
                    settings.audio_source = mode;
                }
            }
            ActivePicker::Language => {
                if let Some(&lang) = AppLanguage::ALL.get(idx) {
                    settings.language = lang;
                }
            }
            ActivePicker::DevCategory => {
                if let Some(&cat) = DevCategory::ALL.get(idx) {
                    *dev_category = cat;
                    ui.input.reset_scroll();
                }
            }
        }
        *active_picker = None;
        ui.input.reset_picker_scroll();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::{
        COPY_BYTES_PER_ROW_ALIGNMENT, Extent3d, MapMode, PollType, TexelCopyBufferInfo,
        TexelCopyBufferLayout, TextureDescriptor, TextureDimension, TextureUsages,
    };

    #[test]
    fn ui_uniform_and_instance_layouts_are_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<UiGlobalsUniform>(), 16);
        assert_eq!(std::mem::size_of::<UiRectInstance>(), 96);
        assert_eq!(std::mem::size_of::<UiRectInstance>() % 16, 0);
        assert_eq!(std::mem::size_of::<ParentPlaneUniforms>(), 80);
        assert_eq!(std::mem::size_of::<ParentPlaneUniforms>() % 16, 0);
    }

    #[test]
    fn only_english_and_czech_languages_exist() {
        assert_eq!(AppLanguage::ALL, [AppLanguage::En, AppLanguage::Cs]);
        let cs_json: AppLanguage = serde_json::from_str("\"cs\"").expect("cs");
        assert_eq!(cs_json, AppLanguage::Cs);
        let legacy_json: AppLanguage = serde_json::from_str("\"system\"").expect("fallback");
        assert_eq!(legacy_json, AppLanguage::En);
    }

    impl SettingsView {
        fn feather_bars(&self) -> usize {
            self.rects
                .iter()
                .filter(|r| (r.params[3] - SHAPE_FEATHER_BAR).abs() < 0.01)
                .count()
        }
    }

    #[test]
    fn custom_grid_density_page_displays_live_pattern_in_en_and_cs() {
        let themes = ThemeRegistry::default();
        let mut settings = VitaSettings::default();
        settings.set_custom_grid_dimensions(6, 5);
        let mut view = SettingsView::new(SettingsPage::GridDensity);
        for (language, count) in [
            (AppLanguage::Cs, "33 na stránku"),
            (AppLanguage::En, "33 per page"),
        ] {
            settings.language = language;
            view.build(&mut settings, &themes, [820.0, 520.0], 2.0, true);
            assert!(!view.rects.is_empty());
            assert!(!view.parent_texts.is_empty());
            assert!(
                view.texts
                    .iter()
                    .any(|t| t.key.text.contains("5-6-5-6-5-6") && t.key.text.contains(count))
            );
        }
    }

    #[test]
    fn back_closes_the_picker_before_leaving_the_page() {
        let mut view = SettingsView::new(SettingsPage::ThemeAndDisplay);
        view.active_picker = Some(ActivePicker::WaveTheme);
        assert!(view.go_back());
        assert_eq!(view.active_picker, None);
        assert_eq!(view.page, SettingsPage::ThemeAndDisplay);
        assert!(view.go_back());
        assert_eq!(view.page, SettingsPage::Root);
        assert!(!view.go_back());
    }

    #[test]
    fn app_library_toggles_automatic_refresh() {
        let mut settings: VitaSettings = serde_json::from_str("{}").unwrap();
        assert!(settings.watch_app_folders);
        let themes = ThemeRegistry::default();
        let mut view = SettingsView::new(SettingsPage::LanguageAndSystem);
        let size = [820.0, 1000.0];
        view.build(&mut settings, &themes, size, 1.0, true);
        let label = L10n::new(settings.language).watch_app_folders();
        let row = view.texts.iter().find(|t| t.key.text == label).unwrap().rect_pt;
        let point = Some([300.0, row.y + row.h * 0.5]);
        view.input.pressed_pos = point;
        view.input.click_pos = point;
        view.build(&mut settings, &themes, size, 1.0, true);
        assert!(!settings.watch_app_folders);
        settings.reset_developer_parameters();
        assert!(!settings.watch_app_folders);
    }

    #[test]
    fn restoring_a_hidden_app_requests_a_rescan() {
        let mut settings = VitaSettings::default();
        settings
            .hidden_apps
            .insert("helper".into(), "Updater".into());
        let themes = ThemeRegistry::default();
        let mut view = SettingsView::new(SettingsPage::LanguageAndSystem);
        let size = [820.0, 1400.0];
        view.build(&mut settings, &themes, size, 1.0, true);
        let row = view
            .texts
            .iter()
            .find(|t| t.key.text == "Updater")
            .unwrap()
            .rect_pt;
        let point = Some([300.0, row.y + row.h * 0.5]);
        view.input.pressed_pos = point;
        view.input.click_pos = point;
        let out = view.build(&mut settings, &themes, size, 1.0, true);
        assert_eq!(out.commands, [SettingsCommand::RescanApps]);
        assert!(settings.hidden_apps.is_empty());
    }

    #[test]
    fn clicking_picker_row_keeps_drawer_open_without_auto_selecting() {
        let themes = ThemeRegistry::default();
        let width_pt = 820.0_f32;
        let height_pt = 520.0_f32;
        let size = [width_pt, height_pt];
        let row_y = HEADER_HEIGHT + 30.0;

        // Test clicking BOTH on the left side (outside drawer X) AND on the right side
        // (directly over the theme swatch/chevron, inside drawer X!). Neither may close
        // the drawer or mutate `wave_theme_id` on the opening click.
        for click_x in [240.0_f32, width_pt - 140.0] {
            let mut settings = VitaSettings::default();
            let initial_theme = settings.wave_theme_id.clone();
            let mut view = SettingsView::new(SettingsPage::ThemeAndDisplay);
            view.input = UiInputState {
                pointer_pos: Some([click_x, row_y]),
                pressed_pos: Some([click_x, row_y]),
                click_pos: Some([click_x, row_y]),
                ..UiInputState::default()
            };

            let out = view.build(&mut settings, &themes, size, 2.0, true);
            view.input.end_frame();

            assert_eq!(
                view.active_picker,
                Some(ActivePicker::WaveTheme),
                "picker drawer must stay open after clicking at x={click_x}"
            );
            assert_eq!(
                settings.wave_theme_id, initial_theme,
                "opening click at x={click_x} must not auto-select a theme inside the drawer"
            );
            assert!(out.needs_followup_redraw);

            // On the subsequent frame, clicking option index 1 inside the drawer MUST select it
            // and cleanly close the drawer.
            let drawer_click = [width_pt - 120.0, 16.0 + 54.0 + 24.0];
            view.input.pointer_pos = Some(drawer_click);
            view.input.pressed_pos = Some(drawer_click);
            view.input.click_pos = Some(drawer_click);

            view.build(&mut settings, &themes, size, 2.0, true);
            view.input.end_frame();

            assert_eq!(
                view.active_picker, None,
                "selecting an option inside the drawer should close it"
            );
            assert_eq!(
                settings.wave_theme_id,
                themes.all()[1].id,
                "clicking option #1 in the drawer must apply that theme"
            );
        }
    }

    #[test]
    fn back_button_has_z_priority_over_overlapping_setting_rows() {
        let themes = ThemeRegistry::default();
        let height_pt = 460.0;
        let size = [820.0, height_pt];
        let back_pt = [28.0_f32, height_pt - 30.0];

        // 1. Theme & Display scrolled to the bottom so the last checkbox row ("Show Dock icon" on
        //    macOS / "Use colorful menu bar icon" elsewhere) sits directly behind the Back orb.
        let mut settings = VitaSettings::default();
        let initial_settings = settings.clone();
        let mut view = SettingsView::new(SettingsPage::ThemeAndDisplay);
        view.input.scroll_y = 500.0;

        // Prime scroll clamp so the last row sits squarely at the bottom of the viewport, then
        // capture the unhovered baseline feather-bar count at that exact scroll offset.
        for _ in 0..2 {
            view.build(&mut settings, &themes, size, 2.0, true);
            view.input.end_frame();
        }
        let baseline_feather_bars = view.feather_bars();

        // Sanity-check that hovering at the same Y to the right of the Back/peek gutter DOES
        // highlight the bottom setting row, ensuring our overlap test is non-vacuous.
        view.input.pointer_pos = Some([300.0, back_pt[1]]);
        view.build(&mut settings, &themes, size, 2.0, true);
        view.input.end_frame();
        let row_hovered_feather_bars = view.feather_bars();
        assert!(
            row_hovered_feather_bars > baseline_feather_bars,
            "sanity check: a setting row must overlap y={} when scrolled to bottom",
            back_pt[1]
        );

        // Hover directly over the Back orb: overlapping row MUST NOT highlight, and the Back orb
        // + Back arrow MUST be the topmost (last-drawn) primitives in `rects`.
        view.input.pointer_pos = Some(back_pt);
        view.build(&mut settings, &themes, size, 2.0, true);
        view.input.end_frame();
        let hovered_feather_bars = view.feather_bars();
        assert_eq!(
            hovered_feather_bars, baseline_feather_bars,
            "hovering the Back orb must not highlight an overlapping setting row behind it"
        );
        let orb_idx = view
            .rects
            .iter()
            .rposition(|r| (r.params[3] - SHAPE_BACK_ORB).abs() < 0.01)
            .expect("back orb drawn");
        let arrow_idx = view
            .rects
            .iter()
            .rposition(|r| (r.params[3] - SHAPE_BACK_ARROW).abs() < 0.01)
            .expect("back arrow drawn");
        assert_eq!(
            arrow_idx,
            view.rects.len() - 1,
            "back arrow must draw on top"
        );
        assert_eq!(
            orb_idx,
            view.rects.len() - 2,
            "back orb must draw above all rows"
        );

        // Press down on the Back orb: orb enters pressed state (`params[1] == 0.42`) while the
        // overlapping row still emits zero highlight bars.
        view.input.pointer_pos = Some(back_pt);
        view.input.pressed_pos = Some(back_pt);
        view.input.just_pressed_pos = Some(back_pt);
        view.input.mouse_down = true;
        view.build(&mut settings, &themes, size, 2.0, true);
        view.input.end_frame();
        let pressed_orb = view
            .rects
            .iter()
            .find(|r| (r.params[3] - SHAPE_BACK_ORB).abs() < 0.01)
            .expect("pressed back orb");
        assert!(
            pressed_orb.params[1] > 0.35,
            "pressing the Back orb must switch it to the pressed obsidian style"
        );
        assert_eq!(
            view.feather_bars(),
            baseline_feather_bars,
            "pressing the Back orb must not highlight an overlapping setting row"
        );

        // Release (click) on the Back orb: must navigate back to Root WITHOUT toggling any setting!
        view.input.mouse_down = false;
        view.input.pointer_pos = Some(back_pt);
        view.input.pressed_pos = Some(back_pt);
        view.input.click_pos = Some(back_pt);
        let out = view.build(&mut settings, &themes, size, 2.0, true);
        view.input.end_frame();

        assert_eq!(
            view.page,
            SettingsPage::Root,
            "clicking Back must return to Root"
        );
        assert_eq!(
            settings, initial_settings,
            "clicking Back over a setting row must never toggle that setting"
        );
        assert!(
            !out.has_parent_plane,
            "returned Root frame must not keep subpage plane"
        );
        assert!(
            view.texts
                .iter()
                .any(|t| t.key.text == L10n::new(AppLanguage::En).settings_window_title()),
            "returned frame must immediately show the Root header title"
        );

        // 2. Language & System: "Quit" sits at the very bottom (directly behind the Back orb).
        //    Clicking Back must navigate to Root and never emit `SettingsCommand::Quit`.
        view.page = SettingsPage::LanguageAndSystem;
        view.input = UiInputState {
            pointer_pos: Some(back_pt),
            pressed_pos: Some(back_pt),
            click_pos: Some(back_pt),
            ..UiInputState::default()
        };
        let commands = view.build(&mut settings, &themes, size, 2.0, true).commands;
        assert_eq!(view.page, SettingsPage::Root);
        assert!(
            commands.is_empty(),
            "clicking Back over the Quit row must never emit Quit: {commands:?}"
        );
    }

    #[test]
    fn dragging_between_back_button_and_row_activates_neither() {
        let themes = ThemeRegistry::default();
        let height_pt = 460.0;
        let size = [820.0, height_pt];
        let back_pt = [28.0_f32, height_pt - 30.0];
        let row_pt = [300.0_f32, height_pt - 30.0];

        let mut settings = VitaSettings::default();
        let initial = settings.clone();
        let mut view = SettingsView::new(SettingsPage::ThemeAndDisplay);

        // Prime scroll to bottom so the last checkbox row overlaps `height_pt - 30.0`.
        view.input.scroll_y = 500.0;
        view.build(&mut settings, &themes, size, 2.0, true);
        let bottom_scroll = view.input.scroll_y;

        // A release across the boundary between the Back button and the row activates neither.
        for (press, release) in [(back_pt, row_pt), (row_pt, back_pt)] {
            view.input = UiInputState {
                scroll_y: bottom_scroll,
                pointer_pos: Some(release),
                pressed_pos: Some(press),
                click_pos: Some(release),
                ..UiInputState::default()
            };
            view.build(&mut settings, &themes, size, 2.0, true);
            assert_eq!(view.page, SettingsPage::ThemeAndDisplay);
            assert_eq!(settings, initial);
        }

        // Clicking squarely on the row (outside the Back/peek gutter) still toggles it normally
        view.input = UiInputState {
            scroll_y: bottom_scroll,
            pointer_pos: Some(row_pt),
            pressed_pos: Some(row_pt),
            click_pos: Some(row_pt),
            ..UiInputState::default()
        };
        view.build(&mut settings, &themes, size, 2.0, true);
        assert_eq!(view.page, SettingsPage::ThemeAndDisplay);
        assert_ne!(
            settings, initial,
            "clicking the row outside the Back orb must still toggle the setting"
        );
    }

    #[test]
    fn parent_peek_strip_occludes_row_hover_and_navigates_cleanly() {
        let themes = ThemeRegistry::default();
        let width_pt = 820.0_f32;
        let height_pt = 520.0_f32;
        let size = [width_pt, height_pt];
        let peek_pt = [64.0_f32, 160.0];

        let mut settings = VitaSettings::default();
        let initial_labels = settings.show_labels;
        let mut view = SettingsView::new(SettingsPage::ThemeAndDisplay);

        view.build(&mut settings, &themes, size, 2.0, true);
        let baseline_feathers = view.feather_bars();

        view.input.pointer_pos = Some(peek_pt);
        view.build(&mut settings, &themes, size, 2.0, true);
        assert_eq!(
            view.feather_bars(),
            baseline_feathers,
            "hovering the 3D parent menu peek strip must not highlight the adjacent sub-page row"
        );

        view.input.pressed_pos = Some(peek_pt);
        view.input.click_pos = Some(peek_pt);
        view.build(&mut settings, &themes, size, 2.0, true);
        assert_eq!(view.page, SettingsPage::Root);
        assert_eq!(settings.show_labels, initial_labels);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_offscreen_state(
        gpu: &GpuContext,
        ui_gpu: &mut SettingsUiGpu,
        format: TextureFormat,
        page: SettingsPage,
        picker: Option<ActivePicker>,
        simulate_back_pressed: bool,
        settings: &mut VitaSettings,
        themes: &ThemeRegistry,
        filename: &str,
    ) {
        let width_pt = 820.0_f32;
        let height_pt = 520.0_f32;
        let scale = 2.0_f32;
        let width_px = (width_pt * scale) as u32;
        let height_px = (height_pt * scale) as u32;
        let mut ui = SettingsView::new(page);
        ui.active_picker = picker;
        if simulate_back_pressed {
            ui.input.pointer_pos = Some([20.0, height_pt - 20.0]);
            ui.input.pressed_pos = ui.input.pointer_pos;
            ui.input.mouse_down = true;
        }
        let frame_out = ui.build(
            settings,
            themes,
            [width_pt, height_pt],
            scale,
            format.is_srgb(),
        );

        let tex = gpu.device.create_texture(&TextureDescriptor {
            label: Some("Vita Settings Preview Target"),
            size: Extent3d {
                width: width_px,
                height: height_px,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&TextureViewDescriptor::default());
        ui_gpu.render_to_view(gpu, &view, [width_px, height_px], scale, &ui, &frame_out);

        let unpadded_bpr = width_px * 4;
        let align = COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let staging = gpu.device.create_buffer(&BufferDescriptor {
            label: Some("Vita Settings Preview Readback"),
            size: u64::from(padded_bpr) * u64::from(height_px),
            usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut enc = gpu
            .device
            .create_command_encoder(&CommandEncoderDescriptor { label: None });
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &staging,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(height_px),
                },
            },
            Extent3d {
                width: width_px,
                height: height_px,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit(std::iter::once(enc.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = gpu.device.poll(PollType::wait_indefinitely());
        rx.recv().expect("map recv").expect("map ok");

        let mapped = slice.get_mapped_range().expect("mapped");
        let mut rgba = Vec::with_capacity((width_px * height_px * 4) as usize);
        for row in 0..height_px as usize {
            let start = row * padded_bpr as usize;
            rgba.extend_from_slice(&mapped[start..start + unpadded_bpr as usize]);
        }
        drop(mapped);
        staging.unmap();

        let green_pixels = rgba
            .chunks_exact(4)
            .filter(|px| px[1] > px[0] && px[1] > px[2] && px[1] > 80)
            .count();
        assert!(
            green_pixels > 150_000,
            "rendered PS Vita Settings UI should have rich emerald-green backdrop pixels"
        );

        let out_dir = std::path::Path::new("out/verify");
        if std::fs::create_dir_all(out_dir).is_ok() {
            let _ = image::save_buffer(
                out_dir.join(filename),
                &rgba,
                width_px,
                height_px,
                image::ColorType::Rgba8,
            );
        }
    }

    #[test]
    fn headless_settings_ui_pipeline_compiles_and_renders_png() {
        let gpu = GpuContext::new_headless(None).expect("GPU adapter");
        let format = TextureFormat::Rgba8UnormSrgb;
        let mut ui_gpu = SettingsUiGpu::new(&gpu, format);
        let themes = ThemeRegistry::load_with_custom_dir(None);

        let mut settings_en = VitaSettings::default();
        settings_en.developer_mode_enabled = true;

        render_offscreen_state(
            &gpu,
            &mut ui_gpu,
            format,
            SettingsPage::Root,
            None,
            false,
            &mut settings_en,
            &themes,
            "vita_v2_root.png",
        );

        render_offscreen_state(
            &gpu,
            &mut ui_gpu,
            format,
            SettingsPage::ThemeAndDisplay,
            None,
            false,
            &mut settings_en,
            &themes,
            "vita_v2_subpage_3d.png",
        );

        render_offscreen_state(
            &gpu,
            &mut ui_gpu,
            format,
            SettingsPage::ThemeAndDisplay,
            None,
            true,
            &mut settings_en,
            &themes,
            "vita_v2_back_pressed.png",
        );

        let mut settings_cs = VitaSettings::default();
        settings_cs.language = AppLanguage::Cs;
        settings_cs.set_custom_grid_dimensions(6, 5);

        render_offscreen_state(
            &gpu,
            &mut ui_gpu,
            format,
            SettingsPage::GridDensity,
            Some(ActivePicker::GridRows),
            false,
            &mut settings_cs,
            &themes,
            "vita_v2_picker_rows_cs.png",
        );

        render_offscreen_state(
            &gpu,
            &mut ui_gpu,
            format,
            SettingsPage::ThemeAndDisplay,
            Some(ActivePicker::WaveTheme),
            false,
            &mut settings_en,
            &themes,
            "vita_v2_picker_themes.png",
        );
    }
}
