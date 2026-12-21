use std::f32::consts::PI;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use wgpu::util::DeviceExt;
use wgpu::{Buffer, BufferUsages, Device, VertexAttribute, VertexBufferLayout, VertexStepMode};

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct BubbleMeshVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub part_id: f32, // 0 = front convex dome, 1 = glass rim, 2 = back frosted dome
    pub _pad: f32,
}

// UVs are reconstructed from local position in the fragment shader.
const VERTEX_ATTRS: [VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32];

/// Closed double-sided procedural 3D beveled lenticular glass coin mesh matching `BubbleMesh.swift` 1:1.
pub struct BubbleMesh {
    pub vertex_buffer: Buffer,
    pub index_buffer: Buffer,
    pub index_count: u32,
}

impl BubbleMesh {
    #[must_use]
    pub const fn vertex_layout() -> VertexBufferLayout<'static> {
        VertexBufferLayout {
            array_stride: std::mem::size_of::<BubbleMeshVertex>() as wgpu::BufferAddress,
            step_mode: VertexStepMode::Vertex,
            attributes: &VERTEX_ATTRS,
        }
    }

    #[must_use]
    #[allow(clippy::many_single_char_names, clippy::similar_names)]
    pub fn build_geometry(
        segments: usize,
        dome_rings: usize,
        rim_steps: usize,
    ) -> (Vec<BubbleMeshVertex>, Vec<u32>) {
        if segments < 3 || dome_rings == 0 || rim_steps == 0 {
            return (Vec::new(), Vec::new());
        }
        let mut vertices = Vec::with_capacity(2 + (2 * dome_rings + rim_steps + 1) * segments);
        let mut indices = Vec::with_capacity(6 * segments * (2 * dome_rings + rim_steps - 1));
        let circle: Vec<_> = (0..segments)
            .map(|s| (s as f32 / segments as f32 * PI * 2.0).sin_cos())
            .collect();

        let edge_half_thick: f32 = 0.068;
        let dome_height: f32 = 0.155;
        let bevel_inset: f32 = 0.028;
        let cap_r: f32 = 1.0 - bevel_inset;

        let dome_point = |r: f32, sign_z: f32| -> (f32, f32, f32) {
            let clamped_r = r.clamp(0.0, 1.0);
            let t = (clamped_r / cap_r).min(1.0);
            let base_root = 0.22_f32.sqrt();
            let inner_term = (1.0 - t * t * 0.78).max(0.001);
            let inner_root = inner_term.sqrt();
            let dome_profile = inner_root - base_root;
            let norm_scale = 1.0 / (1.0 - base_root);
            let scaled_height = dome_height * dome_profile * norm_scale;
            let z = sign_z * (edge_half_thick + scaled_height);

            let denom = inner_root.max(0.08);
            let dz_dt = -(dome_height * norm_scale * 0.78 * t) / denom;
            let dz_dr = dz_dt / cap_r;
            let len = (-dz_dr).hypot(sign_z).max(1e-6);
            (z, -dz_dr / len, sign_z / len)
        };

        // Each surface has its own boundary vertices so the bevel has a sharp normal seam.
        for part in 0..3 {
            let rim = part == 1;
            let back = part == 2;
            let sign = if back { -1.0 } else { 1.0 };
            let part_id = part as f32;
            let center = vertices.len() as u32;
            if !rim {
                vertices.push(BubbleMeshVertex {
                    position: [0.0, 0.0, dome_point(0.0, sign).0],
                    normal: [0.0, 0.0, sign],
                    part_id,
                    _pad: 0.0,
                });
            }

            // Reverse the back dome to keep all exterior triangles counter-clockwise.
            let mut triangle = |a, b, c| {
                indices.extend(if back { [a, c, b] } else { [a, b, c] });
            };
            let steps = if rim { rim_steps } else { dome_rings };
            for step in usize::from(!rim)..=steps {
                let t = step as f32 / steps as f32;
                let (r, z, nr, nz) = if rim {
                    let phi = (0.5 - t) * PI;
                    let (nz, nr) = phi.sin_cos();
                    (cap_r + bevel_inset * nr, edge_half_thick * nz, nr, nz)
                } else {
                    let r = cap_r * t;
                    let (z, nr, nz) = dome_point(r, sign);
                    (r, z, nr, nz)
                };

                let ring = vertices.len() as u32;
                for (i, &(sin, cos)) in circle.iter().enumerate() {
                    vertices.push(BubbleMeshVertex {
                        position: [r * cos, r * sin, z],
                        normal: normalize3([nr * cos, nr * sin, nz]),
                        part_id,
                        _pad: 0.0,
                    });
                    let a = ring + i as u32;
                    let b = ring + ((i + 1) % segments) as u32;
                    if !rim && step == 1 {
                        triangle(center, a, b);
                    } else if step > 0 {
                        let prev = a - segments as u32;
                        triangle(prev, a, b);
                        triangle(prev, b, b - segments as u32);
                    }
                }
            }
        }

        (vertices, indices)
    }

    #[must_use]
    pub fn new(device: &Device) -> Self {
        let (vertices, indices) = Self::build_geometry(64, 12, 6);
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("AppArea BubbleMesh VB"),
            contents: bytemuck::cast_slice(&vertices),
            usage: BufferUsages::VERTEX,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("AppArea BubbleMesh IB"),
            contents: bytemuck::cast_slice(&indices),
            usage: BufferUsages::INDEX,
        });
        Self {
            vertex_buffer,
            index_buffer,
            index_count: indices.len() as u32,
        }
    }
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    Vec3::from_array(v).normalize_or_zero().to_array()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn bubble_mesh_is_16_byte_aligned_and_all_triangles_face_outward_ccw() {
        assert_eq!(std::mem::size_of::<BubbleMeshVertex>(), 32);
        let (verts, idx) = BubbleMesh::build_geometry(64, 12, 6);
        assert_eq!(verts.len(), 1986);
        assert_eq!(idx.len(), 11136);

        for tri in idx.chunks_exact(3) {
            let v0 = verts[tri[0] as usize];
            let v1 = verts[tri[1] as usize];
            let v2 = verts[tri[2] as usize];
            let p0 = Vec3::from_array(v0.position);
            let p1 = Vec3::from_array(v1.position);
            let p2 = Vec3::from_array(v2.position);
            let face_n = (p1 - p0).cross(p2 - p0);
            let avg_n = (Vec3::from_array(v0.normal)
                + Vec3::from_array(v1.normal)
                + Vec3::from_array(v2.normal))
            .normalize();
            assert!(
                face_n.dot(avg_n) > 0.0,
                "inverted triangle winding detected on part {}",
                v0.part_id
            );
        }
    }
}
