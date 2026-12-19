use std::collections::HashMap;

use glyphon::{
    Attrs, Buffer, Cache, Color, Family, FontSystem, Metrics, Resolution, Shaping, SwashCache,
    TextArea, TextAtlas, TextBounds, TextRenderer, Viewport, Weight, Wrap,
};
use wgpu::{
    CompareFunction, DepthBiasState, DepthStencilState, Device, MultisampleState, Queue,
    RenderPass, StencilState, TextureFormat,
};

use crate::renderer::RendererError;
use crate::renderer::context::{DEPTH_FORMAT, MSAA_SAMPLE_COUNT};

#[derive(Debug, Clone)]
pub struct LabelDrawRequest {
    pub app_id: String,
    pub text: String,
    pub center_x_px: f32,
    pub top_y_px: f32,
    pub max_width_px: f32,
    pub font_size_px: f32,
    pub alpha: f32,
    pub shadow_strength: f32,
    pub scale_factor: f32,
    pub color: [u8; 3],
    pub bold: bool,
}

struct CachedLabelBuffer {
    text: String,
    font_key: u32,
    max_w_key: u32,
    bold: bool,
    buffer: Buffer,
    measured_width_px: f32,
}

/// Multi-script Retina label renderer backed by `glyphon` (`cosmic-text`), executing in a single
/// batched draw inside the primary `4x MSAA + Depth32Float` `RenderPass` with dual dark shadows
/// and clean horizontal ellipsis truncation (`…`).
pub struct LabelRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    viewport: Viewport,
    atlas: TextAtlas,
    text_renderer: TextRenderer,
    buffers: HashMap<String, CachedLabelBuffer>,
}

impl LabelRenderer {
    #[must_use]
    pub fn new(device: &Device, queue: &Queue, color_format: TextureFormat) -> Self {
        let font_system = FontSystem::new();
        let swash_cache = SwashCache::new();
        let cache = Cache::new(device);
        let viewport = Viewport::new(device, &cache);
        let mut atlas = TextAtlas::new(device, queue, &cache, color_format);

        // Mandatory attachment matching for our single 4x MSAA + Depth32Float RenderPass
        let multisample = MultisampleState {
            count: MSAA_SAMPLE_COUNT,
            mask: !0,
            alpha_to_coverage_enabled: false,
        };
        let depth_stencil = Some(DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(false),
            depth_compare: Some(CompareFunction::Always),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        });
        let text_renderer = TextRenderer::new(&mut atlas, device, multisample, depth_stencil);

        Self {
            font_system,
            swash_cache,
            viewport,
            atlas,
            text_renderer,
            buffers: HashMap::new(),
        }
    }

    /// Measures `(full_text_width_px, prefix_width_px)` for exact inline title-bar caret placement.
    pub fn measure_prefix_width(
        &mut self,
        text: &str,
        caret_char_idx: usize,
        font_size_px: f32,
        bold: bool,
    ) -> (f32, f32) {
        let (_, full_w) = measure_single_line(&mut self.font_system, text, font_size_px, bold);
        if caret_char_idx == 0 {
            return (full_w, 0.0);
        }
        let prefix: String = text.chars().take(caret_char_idx).collect();
        let (_, pref_w) = measure_single_line(&mut self.font_system, &prefix, font_size_px, bold);
        (full_w, pref_w)
    }

    pub fn prepare(
        &mut self,
        device: &Device,
        queue: &Queue,
        width_px: u32,
        height_px: u32,
        requests: &[LabelDrawRequest],
    ) -> Result<(), RendererError> {
        self.viewport.update(
            queue,
            Resolution {
                width: width_px.max(1),
                height: height_px.max(1),
            },
        );

        if requests.is_empty() {
            self.text_renderer
                .prepare(
                    device,
                    queue,
                    &mut self.font_system,
                    &mut self.atlas,
                    &self.viewport,
                    std::iter::empty::<TextArea<'_>>(),
                    &mut self.swash_cache,
                )
                .map_err(|e| RendererError::TextPrepare(format!("{e:?}")))?;
            return Ok(());
        }

        if self.buffers.len() > 512 {
            self.buffers.clear();
        }

        // Ensure every visible label is shaped & ellipsis-truncated cleanly to fit `max_width_px`
        for req in requests {
            let font_key = (req.font_size_px * 10.0).round() as u32;
            let max_w_key = req.max_width_px.round() as u32;
            let needs_build = self.buffers.get(&req.app_id).is_none_or(|cached| {
                cached.text != req.text
                    || cached.font_key != font_key
                    || cached.max_w_key != max_w_key
                    || cached.bold != req.bold
            });
            if needs_build {
                let entry = build_truncated_label_buffer(
                    &mut self.font_system,
                    &req.text,
                    req.font_size_px,
                    req.max_width_px,
                    font_key,
                    max_w_key,
                    req.bold,
                );
                self.buffers.insert(req.app_id.clone(), entry);
            }
        }

        // Assemble dual-layer soft dark drop shadows + crisp foreground text areas
        let mut areas: Vec<TextArea<'_>> = Vec::with_capacity(requests.len() * 3);
        let max_x = width_px as i32;
        let max_y = height_px as i32;

        for req in requests {
            if req.alpha <= 0.01 {
                continue;
            }
            let Some(cached) = self.buffers.get(&req.app_id) else {
                continue;
            };
            let left = req.center_x_px - cached.measured_width_px * 0.5;
            let top = req.top_y_px;
            let bounds = TextBounds {
                left: 0,
                top: 0,
                right: max_x,
                bottom: max_y,
            };

            if req.shadow_strength > 0.05 {
                let s = req.scale_factor.max(1.0);
                // Layer 1: broader soft drop shadow
                let soft_a = ((req.alpha * 0.48 * req.shadow_strength).clamp(0.0, 0.85) * 255.0) as u8;
                areas.push(TextArea {
                    buffer: &cached.buffer,
                    left,
                    top: top + 1.4 * s,
                    scale: 1.0,
                    bounds,
                    default_color: Color::rgba(0, 6, 18, soft_a),
                    custom_glyphs: &[],
                });
                // Layer 2: tight crisp contrast halo behind glyphs for bright silk waves
                let tight_a = ((req.alpha * 0.62 * req.shadow_strength).clamp(0.0, 0.90) * 255.0) as u8;
                areas.push(TextArea {
                    buffer: &cached.buffer,
                    left,
                    top: top + 0.6 * s,
                    scale: 1.0,
                    bounds,
                    default_color: Color::rgba(0, 4, 12, tight_a),
                    custom_glyphs: &[],
                });
            }

            let fg_a = (req.alpha.clamp(0.0, 1.0) * 255.0) as u8;
            areas.push(TextArea {
                buffer: &cached.buffer,
                left,
                top,
                scale: 1.0,
                bounds,
                default_color: Color::rgba(req.color[0], req.color[1], req.color[2], fg_a),
                custom_glyphs: &[],
            });
        }

        self.text_renderer
            .prepare(
                device,
                queue,
                &mut self.font_system,
                &mut self.atlas,
                &self.viewport,
                areas,
                &mut self.swash_cache,
            )
            .map_err(|e| RendererError::TextPrepare(format!("{e:?}")))?;
        Ok(())
    }

    pub fn render<'pass>(&'pass self, pass: &mut RenderPass<'pass>) -> Result<(), RendererError> {
        self.text_renderer
            .render(&self.atlas, &self.viewport, pass)
            .map_err(|e| RendererError::TextRender(format!("{e:?}")))
    }

    pub fn trim_atlas(&mut self) {
        self.atlas.trim();
    }
}

fn measure_single_line(
    font_system: &mut FontSystem,
    text: &str,
    font_size_px: f32,
    bold: bool,
) -> (Buffer, f32) {
    let line_height = (font_size_px * 1.28).max(font_size_px + 2.0);
    let mut buffer = Buffer::new(font_system, Metrics::new(font_size_px, line_height));
    buffer.set_wrap(Wrap::None);
    buffer.set_size(Some(4096.0), Some(line_height * 2.0));
    let attrs = Attrs::new()
        .family(Family::SansSerif)
        .weight(if bold { Weight::SEMIBOLD } else { Weight::MEDIUM });
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);

    let width = buffer
        .layout_runs()
        .next()
        .map_or(0.0, |run| run.line_w);
    (buffer, width)
}

fn build_truncated_label_buffer(
    font_system: &mut FontSystem,
    text: &str,
    font_size_px: f32,
    max_width_px: f32,
    font_key: u32,
    max_w_key: u32,
    bold: bool,
) -> CachedLabelBuffer {
    let (buf, width) = measure_single_line(font_system, text, font_size_px, bold);
    if width <= max_width_px || text.chars().count() <= 2 {
        return CachedLabelBuffer {
            text: text.to_owned(),
            font_key,
            max_w_key,
            bold,
            buffer: buf,
            measured_width_px: width,
        };
    }

    // Binary search character boundary fitting `prefix + "…"` within `max_width_px`
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 1usize;
    let mut hi = chars.len().saturating_sub(1);
    let mut best_str = format!("{}…", chars[0]);

    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        let (_, w) = measure_single_line(font_system, &candidate, font_size_px, bold);
        if w <= max_width_px {
            best_str = candidate;
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }

    let (final_buf, final_w) = measure_single_line(font_system, &best_str, font_size_px, bold);
    CachedLabelBuffer {
        text: text.to_owned(),
        font_key,
        max_w_key,
        bold,
        buffer: final_buf,
        measured_width_px: final_w,
    }
}
