use std::borrow::Cow;
use std::collections::HashMap;

use glyphon::{
    Attrs, Buffer, Cache, Family, FontSystem, Metrics, Resolution, Shaping, SwashCache, TextArea,
    TextAtlas, TextBounds, TextRenderer, Viewport, Weight, Wrap,
};
use wgpu::{CompareFunction, Device, Queue, RenderPass};

use crate::renderer::context::{LAUNCHER_MSAA, launcher_depth};
use crate::renderer::{ColorTarget, RendererError};

#[derive(Debug, Clone)]
pub struct LabelDrawRequest<'a> {
    pub app_id: Cow<'a, str>,
    pub text: Cow<'a, str>,
    pub center_x_px: f32,
    pub top_y_px: f32,
    pub max_width_px: f32,
    pub font_size_px: f32,
    pub alpha: f32,
    pub shadow_strength: f32,
    pub scale_factor: f32,
    pub color: [u8; 3],
    pub bold: bool,
    pub left_aligned: bool,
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
    target: ColorTarget,
    font_system: FontSystem,
    swash_cache: SwashCache,
    viewport: Viewport,
    atlas: TextAtlas,
    text_renderer: TextRenderer,
    buffers: HashMap<String, CachedLabelBuffer>,
}

impl LabelRenderer {
    #[must_use]
    pub fn new(device: &Device, queue: &Queue, target: impl Into<ColorTarget>) -> Self {
        let target = target.into();
        let font_system = FontSystem::new();
        let swash_cache = SwashCache::new();
        let cache = Cache::new(device);
        let viewport = Viewport::new(device, &cache);
        let mut atlas = TextAtlas::new(device, queue, &cache, target.format);

        let text_renderer = TextRenderer::new(
            &mut atlas,
            device,
            LAUNCHER_MSAA,
            Some(launcher_depth(false, CompareFunction::Always)),
        );

        Self {
            target,
            font_system,
            swash_cache,
            viewport,
            atlas,
            text_renderer,
            buffers: HashMap::new(),
        }
    }

    /// Ensures `key`'s shaped/truncated label buffer is cached and returns its rendered width in px
    /// (zero shaping on steady frames when text, font size, max width, and weight are unchanged).
    pub fn cached_line_width(
        &mut self,
        key: &str,
        text: &str,
        font_size_px: f32,
        max_width_px: f32,
        bold: bool,
    ) -> f32 {
        let font_key = (font_size_px * 10.0).round() as u32;
        let max_w_key = max_width_px.round() as u32;
        if let Some(cached) = self.buffers.get(key)
            && cached.text == text
            && cached.font_key == font_key
            && cached.max_w_key == max_w_key
            && cached.bold == bold
        {
            return cached.measured_width_px;
        }

        let (buffer, measured_width_px) = truncated_line(
            &mut self.font_system,
            text,
            font_size_px,
            max_width_px,
            bold,
        );
        self.buffers.insert(
            key.to_owned(),
            CachedLabelBuffer {
                text: text.to_owned(),
                font_key,
                max_w_key,
                bold,
                buffer,
                measured_width_px,
            },
        );
        measured_width_px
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
        let Some((end, _)) = text.char_indices().nth(caret_char_idx) else {
            return (full_w, full_w);
        };
        let (_, pref_w) =
            measure_single_line(&mut self.font_system, &text[..end], font_size_px, bold);
        (full_w, pref_w)
    }

    pub fn prepare(
        &mut self,
        device: &Device,
        queue: &Queue,
        width_px: u32,
        height_px: u32,
        requests: &[LabelDrawRequest<'_>],
    ) -> Result<(), RendererError> {
        self.viewport.update(
            queue,
            Resolution {
                width: width_px.max(1),
                height: height_px.max(1),
            },
        );

        if self.buffers.len() > 512 {
            self.buffers.clear();
        }

        let visible = requests.iter().filter(|req| req.alpha > 0.01);
        for req in visible.clone() {
            self.cached_line_width(
                &req.app_id,
                &req.text,
                req.font_size_px,
                req.max_width_px,
                req.bold,
            );
        }

        // Stream each pair of shadows and its foreground directly into glyphon.
        let bounds = TextBounds {
            left: 0,
            top: 0,
            right: width_px as i32,
            bottom: height_px as i32,
        };
        let areas = visible
            .filter_map(|req| Some((req, self.buffers.get(req.app_id.as_ref())?)))
            .flat_map(|(req, cached)| {
                let left = if req.left_aligned {
                    req.center_x_px
                } else {
                    req.center_x_px - cached.measured_width_px * 0.5
                };
                // Glyphon bins X per glyph and truncates Y per area. Snap the shaped
                // line once so floating bubbles can't change glyphs or shadow spacing.
                let left = left.round();
                let top = req.top_y_px.round();
                let area = |offset: f32, rgb, alpha: f32| TextArea {
                    buffer: &cached.buffer,
                    left,
                    top: top + (offset * req.scale_factor.max(1.0)).round(),
                    scale: 1.0,
                    bounds,
                    default_color: self.target.glyph_color(rgb, (alpha * 255.0) as u8),
                    custom_glyphs: &[],
                };
                let shadow = |offset, color, weight: f32, cap| {
                    (req.shadow_strength > 0.05).then(|| {
                        area(
                            offset,
                            color,
                            (req.alpha * weight * req.shadow_strength).clamp(0.0, cap),
                        )
                    })
                };
                [
                    shadow(1.4, [0, 6, 18], 0.48, 0.85),
                    shadow(0.6, [0, 4, 12], 0.62, 0.90),
                    Some(area(0.0, req.color, req.alpha.clamp(0.0, 1.0))),
                ]
                .into_iter()
                .flatten()
            });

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
    let attrs = Attrs::new().family(Family::SansSerif).weight(if bold {
        Weight::SEMIBOLD
    } else {
        Weight::MEDIUM
    });
    buffer.set_text(text, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(font_system, false);

    let width = buffer.layout_runs().next().map_or(0.0, |run| run.line_w);
    (buffer, width)
}

fn truncated_line(
    font_system: &mut FontSystem,
    text: &str,
    font_size_px: f32,
    max_width_px: f32,
    bold: bool,
) -> (Buffer, f32) {
    let mut measure = |s: &str| measure_single_line(font_system, s, font_size_px, bold);
    let mut best = measure(text);
    if best.1 <= max_width_px || text.chars().nth(2).is_none() {
        return best;
    }

    // Keep the longest fitting shaped prefix, showing at least one character.
    let mut candidate = String::with_capacity(text.len() + '…'.len_utf8());
    let mut lo = 1;
    let mut hi = text.chars().count() - 1;
    while lo <= hi {
        let mid = usize::midpoint(lo, hi);
        candidate.clear();
        candidate.extend(text.chars().take(mid));
        candidate.push('…');
        let line = measure(&candidate);
        if line.1 <= max_width_px || mid == 1 {
            best = line;
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_keeps_a_unicode_prefix_even_at_tiny_widths() {
        let mut fonts = FontSystem::new();
        let text = "Česká klávesnice";
        let (_, width) = measure_single_line(&mut fonts, "Čes…", 16.0, false);
        for (limit, expected) in [(0.0, "Č…"), (width, "Čes…"), (4096.0, text)] {
            let (line, _) = truncated_line(&mut fonts, text, 16.0, limit, false);
            assert_eq!(line.layout_runs().next().unwrap().text, expected);
        }
    }
}
