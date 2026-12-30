// Portable Gamma-Correct Render-Pass Mipmap Downsample Blit
// Reads mip (k-1) from Rgba8UnormSrgb (hardware linearizes) and writes mip k (hardware sRGB-encodes).

@group(0) @binding(0)
var src_tex: texture_2d<f32>;

@group(0) @binding(1)
var src_sampler: sampler;

struct BlitOut {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> BlitOut {
    let uv = vec2f(f32((vid << 1u) & 2u), f32(vid & 2u));
    return BlitOut(vec4f(uv * 2.0 - 1.0, 0.0, 1.0), vec2f(uv.x, 1.0 - uv.y));
}

@fragment
fn fs_main(in: BlitOut) -> @location(0) vec4f {
    return textureSample(src_tex, src_sampler, in.uv);
}
