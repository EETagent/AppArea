mod color;
pub mod context;
pub mod exporter;
pub mod mesh;
pub mod mipmap;
pub mod pipelines;
pub mod text;
pub mod texture_array;

use thiserror::Error;

pub use color::ColorTarget;

#[derive(Debug, Error)]
pub enum RendererError {
    #[error("failed to acquire a compatible GPU adapter (hardware or fallback)")]
    NoAdapter,
    #[error("failed to request wgpu device: {0}")]
    RequestDevice(#[from] wgpu::RequestDeviceError),
    #[error("failed to create wgpu surface: {0}")]
    CreateSurface(#[from] wgpu::CreateSurfaceError),
    #[error("surface has no supported texture formats")]
    NoSurfaceFormat,
    #[error("glyphon text prepare error: {0}")]
    TextPrepare(String),
    #[error("glyphon text render error: {0}")]
    TextRender(String),
    #[error("offscreen export I/O or encoding error: {0}")]
    Export(String),
}
