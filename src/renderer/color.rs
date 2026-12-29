use glam::{Mat3, Vec3};
use wgpu::{SurfaceColorSpace, SurfaceConfiguration, TextureFormat};

/// The attachment controls the transfer function. The surface controls the primaries.
#[derive(Clone, Copy)]
pub struct ColorTarget {
    pub(crate) format: TextureFormat,
    pub(crate) display_p3: bool,
}

impl From<&SurfaceConfiguration> for ColorTarget {
    fn from(config: &SurfaceConfiguration) -> Self {
        Self {
            format: config
                .view_formats
                .first()
                .copied()
                .unwrap_or(config.format),
            display_p3: config.color_space == SurfaceColorSpace::DisplayP3,
        }
    }
}

impl From<TextureFormat> for ColorTarget {
    fn from(format: TextureFormat) -> Self {
        Self {
            format,
            display_p3: false,
        }
    }
}

impl ColorTarget {
    pub(crate) fn view(self, frame: &wgpu::SurfaceTexture) -> wgpu::TextureView {
        frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.format),
            ..Default::default()
        })
    }

    pub(crate) fn shader_constants(self) -> [(&'static str, f64); 2] {
        [
            ("TARGET_IS_SRGB", f64::from(self.format.is_srgb())),
            ("TARGET_IS_P3", f64::from(self.display_p3)),
        ]
    }

    // Same D65 linear sRGB -> Display P3 transform as color.wgsl, for clears and glyphon.
    pub(crate) fn rgb(self, rgb: [u8; 3]) -> [f32; 3] {
        const TO_P3: Mat3 = Mat3::from_cols(
            Vec3::new(0.822_462, 0.033_194_2, 0.017_082_63),
            Vec3::new(0.177_538, 0.966_805_8, 0.072_397_44),
            Vec3::new(0.0, 0.0, 0.910_519_96),
        );
        let encoded = rgb.map(|c| f32::from(c) / 255.0);
        if !self.format.is_srgb() {
            return encoded;
        }
        let linear = encoded.map(|c| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        if self.display_p3 {
            (TO_P3 * Vec3::from_array(linear)).to_array()
        } else {
            linear
        }
    }

    // Glyphon takes encoded bytes and linearizes them in its vertex shader.
    pub(crate) fn glyph_color(self, rgb: [u8; 3], alpha: u8) -> glyphon::Color {
        let [r, g, b] = if self.display_p3 && rgb != [rgb[0]; 3] {
            self.rgb(rgb).map(|c| {
                let v = if c <= 0.003_130_8 {
                    c * 12.92
                } else {
                    1.055 * c.powf(1.0 / 2.4) - 0.055
                };
                (v * 255.0).round() as u8
            })
        } else {
            rgb
        };
        glyphon::Color::rgba(r, g, b, alpha)
    }
}

#[cfg(test)]
impl ColorTarget {
    pub(crate) const TEST_P3: Self = Self {
        format: TextureFormat::Rgba8UnormSrgb,
        display_p3: true,
    };

    // Compare GPU output with the CPU path, allowing for 8-bit rounding between blends.
    pub(crate) fn assert_p3_matches(self, srgb: &[u8], p3: &[u8], stride: usize, tolerance: u8) {
        assert_eq!(srgb.len(), p3.len());
        assert!(srgb.iter().zip(p3).any(|(a, b)| a.abs_diff(*b) > 10));
        let pixels = srgb.as_chunks::<4>().0.iter().zip(p3.as_chunks::<4>().0);
        for (&[r, g, b, a], pixel) in pixels.step_by(stride) {
            let expected = self.glyph_color([r, g, b], a).as_rgba();
            assert_eq!(a, pixel[3]);
            assert!(
                pixel
                    .iter()
                    .zip(expected)
                    .all(|(x, y)| x.abs_diff(y) <= tolerance),
                "expected {expected:?}, got {pixel:?}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_p3_preserves_alpha_and_maps_srgb_primaries() {
        for (srgb, p3) in [
            ([255, 0, 0], [234, 51, 35]),
            ([0, 255, 0], [117, 251, 76]),
            ([0, 0, 255], [0, 0, 245]),
            ([128; 3], [128; 3]),
        ] {
            let [r, g, b] = p3;
            assert_eq!(
                ColorTarget::TEST_P3.glyph_color(srgb, 73).as_rgba(),
                [r, g, b, 73]
            );
        }
    }
}
