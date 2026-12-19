use std::f32::consts::PI;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use wgpu::util::DeviceExt;
use wgpu::{Buffer, BufferUsages, Device, VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode};

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct BubbleMeshVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub part_id: f32, // 0 = front convex dome, 1 = glass rim, 2 = back frosted dome
    pub _pad: [f32; 3],
}

const VERTEX_ATTRS: [VertexAttribute; 4] = [
    VertexAttribute {
        format: VertexFormat::Float32x3,
        offset: 0,
        shader_location: 0,
    },
    VertexAttribute {
        format: VertexFormat::Float32x3,
        offset: 12,
        shader_location: 1,
    },
    VertexAttribute {
        format: VertexFormat::Float32x2,
        offset: 24,
        shader_location: 2,
    },
    VertexAttribute {
        format: VertexFormat::Float32,
        offset: 32,
        shader_location: 3,
    },
];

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
        let mut vertices = Vec::new();
        let mut indices = Vec::new();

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

        // 1. FRONT CONVEX DOME (part_id = 0.0)
        let front_center_idx = vertices.len() as u32;
        let (fc_z, _, _) = dome_point(0.0, 1.0);
        vertices.push(BubbleMeshVertex {
            position: [0.0, 0.0, fc_z],
            normal: [0.0, 0.0, 1.0],
            uv: [0.5, 0.5],
            part_id: 0.0,
            _pad: [0.0; 3],
        });

        let front_ring_start = vertices.len() as u32;
        for ring in 1..=dome_rings {
            let frac = ring as f32 / dome_rings as f32;
            let r = cap_r * frac;
            let (z, nr, nz) = dome_point(r, 1.0);
            for s in 0..segments {
                let theta = (s as f32 / segments as f32) * PI * 2.0;
                let (sa, ca) = theta.sin_cos();
                let x = r * ca;
                let y = r * sa;
                let n = normalize3([nr * ca, nr * sa, nz]);
                vertices.push(BubbleMeshVertex {
                    position: [x, y, z],
                    normal: n,
                    uv: [0.5 + x * 0.5, 0.5 - y * 0.5],
                    part_id: 0.0,
                    _pad: [0.0; 3],
                });
            }
        }

        for s in 0..segments {
            let next_s = (s + 1) % segments;
            indices.push(front_center_idx);
            indices.push(front_ring_start + s as u32);
            indices.push(front_ring_start + next_s as u32);
        }
        for ring in 0..(dome_rings - 1) {
            let r0 = front_ring_start + (ring * segments) as u32;
            let r1 = front_ring_start + ((ring + 1) * segments) as u32;
            for s in 0..segments {
                let next_s = (s + 1) % segments;
                indices.push(r0 + s as u32);
                indices.push(r1 + s as u32);
                indices.push(r1 + next_s as u32);

                indices.push(r0 + s as u32);
                indices.push(r1 + next_s as u32);
                indices.push(r0 + next_s as u32);
            }
        }

        // 2. EXTRUDED ROUNDED GLASS RIM / BEVEL (part_id = 1.0)
        let rim_start = vertices.len() as u32;
        for step in 0..=rim_steps {
            let u = step as f32 / rim_steps as f32;
            let phi = (0.5 - u) * PI; // +PI/2 -> -PI/2
            let r = cap_r + bevel_inset * phi.cos();
            let z = edge_half_thick * phi.sin();
            let nr = phi.cos();
            let nz = phi.sin();

            for s in 0..segments {
                let theta = (s as f32 / segments as f32) * PI * 2.0;
                let (sa, ca) = theta.sin_cos();
                let x = r * ca;
                let y = r * sa;
                let n = normalize3([nr * ca, nr * sa, nz]);
                vertices.push(BubbleMeshVertex {
                    position: [x, y, z],
                    normal: n,
                    uv: [0.5 + x * 0.5, 0.5 - y * 0.5],
                    part_id: 1.0,
                    _pad: [0.0; 3],
                });
            }
        }

        for step in 0..rim_steps {
            let r0 = rim_start + (step * segments) as u32;
            let r1 = rim_start + ((step + 1) * segments) as u32;
            for s in 0..segments {
                let next_s = (s + 1) % segments;
                indices.push(r0 + s as u32);
                indices.push(r1 + s as u32);
                indices.push(r1 + next_s as u32);

                indices.push(r0 + s as u32);
                indices.push(r1 + next_s as u32);
                indices.push(r0 + next_s as u32);
            }
        }

        // 3. BACK CONVEX FROSTED DOME (part_id = 2.0)
        let back_center_idx = vertices.len() as u32;
        let (bc_z, _, _) = dome_point(0.0, -1.0);
        vertices.push(BubbleMeshVertex {
            position: [0.0, 0.0, bc_z],
            normal: [0.0, 0.0, -1.0],
            uv: [0.5, 0.5],
            part_id: 2.0,
            _pad: [0.0; 3],
        });

        let back_ring_start = vertices.len() as u32;
        for ring in 1..=dome_rings {
            let frac = ring as f32 / dome_rings as f32;
            let r = cap_r * frac;
            let (z, nr, nz) = dome_point(r, -1.0);
            for s in 0..segments {
                let theta = (s as f32 / segments as f32) * PI * 2.0;
                let (sa, ca) = theta.sin_cos();
                let x = r * ca;
                let y = r * sa;
                let n = normalize3([nr * ca, nr * sa, nz]);
                vertices.push(BubbleMeshVertex {
                    position: [x, y, z],
                    normal: n,
                    uv: [0.5 + x * 0.5, 0.5 - y * 0.5],
                    part_id: 2.0,
                    _pad: [0.0; 3],
                });
            }
        }

        // Outward CCW winding on back dome (facing -Z)
        for s in 0..segments {
            let next_s = (s + 1) % segments;
            indices.push(back_center_idx);
            indices.push(back_ring_start + next_s as u32);
            indices.push(back_ring_start + s as u32);
        }
        for ring in 0..(dome_rings - 1) {
            let r0 = back_ring_start + (ring * segments) as u32;
            let r1 = back_ring_start + ((ring + 1) * segments) as u32;
            for s in 0..segments {
                let next_s = (s + 1) % segments;
                indices.push(r0 + s as u32);
                indices.push(r1 + next_s as u32);
                indices.push(r1 + s as u32);

                indices.push(r0 + s as u32);
                indices.push(r0 + next_s as u32);
                indices.push(r1 + next_s as u32);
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
        assert_eq!(std::mem::size_of::<BubbleMeshVertex>() % 16, 0);
        let (verts, idx) = BubbleMesh::build_geometry(64, 12, 6);
        assert!(!verts.is_empty());
        assert_eq!(idx.len() % 3, 0);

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
