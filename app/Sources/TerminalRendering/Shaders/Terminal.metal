// The terminal's shaders: instanced quads for rectangles (cell backgrounds, the cursor,
// underlines) and for glyphs from the glyph atlas.
//
// Compiled ahead of time by `cargo xtask` into `default.metallib` (docs/workflow/build.md).
// The structs here mirror the ones in FrameInstances.swift byte for byte; the Swift tests
// check their sizes.
//
// Coordinates are device pixels with the origin at the top left of the drawable and y
// pointing down. Every quad lies on whole pixels, so glyphs are copied from the atlas
// texel for pixel, with no filtering.

#include <metal_stdlib>
using namespace metal;

/// Per-frame values, set with `setVertexBytes`.
struct FrameUniforms {
    /// The drawable's size in pixels.
    float2 viewportSize;
    /// How far the content is moved up, in pixels. Rounded to whole pixels here, so glyphs
    /// stay sharp while the offset itself moves continuously.
    float scrollOffset;
};

/// A solid rectangle.
struct RectInstance {
    packed_float2 origin;
    packed_float2 size;
    /// RGBA, 8 bits each, red in the lowest byte.
    uint color;
};

/// Which atlas texture a glyph is in.
enum GlyphAtlasKind : uint {
    /// Coverage only; tinted with the instance's color.
    glyphAtlasCoverage = 0,
    /// Premultiplied color (emoji); drawn as is.
    glyphAtlasColor = 1,
};

/// A glyph copied from the atlas.
struct GlyphInstance {
    packed_float2 origin;
    packed_ushort2 atlasOrigin;
    packed_ushort2 size;
    /// RGBA, 8 bits each, red in the lowest byte. Ignored for color glyphs.
    uint color;
    GlyphAtlasKind atlas;
};

/// The corners of a quad, drawn as a four-vertex triangle strip.
constant float2 quadCorners[4] = {float2(0, 0), float2(1, 0), float2(0, 1), float2(1, 1)};

static float4 clipPosition(float2 pixel, constant FrameUniforms &uniforms) {
    float2 scrolled = pixel - float2(0, round(uniforms.scrollOffset));
    float2 normalized = scrolled / uniforms.viewportSize * 2.0 - 1.0;
    return float4(normalized.x, -normalized.y, 0, 1);
}

struct RectFragmentIn {
    float4 position [[position]];
    float4 color [[flat]];
};

vertex RectFragmentIn rectVertex(
    uint vertexID [[vertex_id]],
    uint instanceID [[instance_id]],
    constant FrameUniforms &uniforms [[buffer(0)]],
    device const RectInstance *rects [[buffer(1)]]
) {
    RectInstance rect = rects[instanceID];
    float2 pixel = float2(rect.origin) + float2(rect.size) * quadCorners[vertexID];
    RectFragmentIn out;
    out.position = clipPosition(pixel, uniforms);
    out.color = unpack_unorm4x8_to_float(rect.color);
    return out;
}

fragment float4 rectFragment(RectFragmentIn in [[stage_in]]) {
    return in.color;
}

struct GlyphFragmentIn {
    float4 position [[position]];
    /// The atlas texel under this pixel, plus one half.
    float2 atlasPosition;
    float4 color [[flat]];
    uint atlas [[flat]];
};

vertex GlyphFragmentIn glyphVertex(
    uint vertexID [[vertex_id]],
    uint instanceID [[instance_id]],
    constant FrameUniforms &uniforms [[buffer(0)]],
    device const GlyphInstance *glyphs [[buffer(1)]]
) {
    GlyphInstance glyph = glyphs[instanceID];
    float2 corner = quadCorners[vertexID];
    float2 size = float2(glyph.size);
    GlyphFragmentIn out;
    out.position = clipPosition(float2(glyph.origin) + size * corner, uniforms);
    out.atlasPosition = float2(glyph.atlasOrigin) + size * corner;
    out.color = unpack_unorm4x8_to_float(glyph.color);
    out.atlas = glyph.atlas;
    return out;
}

/// Returns a premultiplied color, blended with (one, one minus source alpha).
fragment float4 glyphFragment(
    GlyphFragmentIn in [[stage_in]],
    texture2d<float, access::read> coverageAtlas [[texture(0)]],
    texture2d<float, access::read> colorAtlas [[texture(1)]]
) {
    uint2 texel = uint2(in.atlasPosition);
    switch (GlyphAtlasKind(in.atlas)) {
    case glyphAtlasColor:
        return colorAtlas.read(texel);
    case glyphAtlasCoverage:
        float coverage = coverageAtlas.read(texel).r;
        return float4(in.color.rgb * coverage, coverage);
    }
}
