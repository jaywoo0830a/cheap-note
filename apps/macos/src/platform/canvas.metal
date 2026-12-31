#include <metal_stdlib>
using namespace metal;

// Twelve bytes a corner: the two that place it, and the four that colour it packed into one word.
//
// The colour was four floats here — sixteen of the twenty-four bytes a vertex took — and every corner of
// every stroke carried its own copy of a colour the whole stroke already agrees on. A page of writing is
// about 1.7 million corners, which was forty megabytes uploaded three times over, on a surface that is
// re-drawn a hundred and forty-four times a second. Four bytes of unorm is 255 steps a channel, which is
// what the display has anyway.
struct Vertex { packed_float2 position; uchar4 colour; };
struct Varyings { float4 position [[position]]; float4 colour; };

// A pixel of the window in, a corner of the clip volume out. y is turned round here, once: the canvas
// measures downwards from the top and clip space upwards from the middle.
static inline float4 place(float2 position, float2 viewport) {
    return float4(position.x / viewport.x * 2.0 - 1.0,
                  1.0 - position.y / viewport.y * 2.0,
                  0.0, 1.0);
}

vertex Varyings solid_vertex(uint id [[vertex_id]],
                             constant Vertex *vertices [[buffer(0)]],
                             constant float2 &viewport [[buffer(1)]],
                             constant float4 &transform [[buffer(2)]]) {
    // The ink is baked in the paper's own units and placed by `transform` — a scale and a shift, in device
    // pixels. The desk, the page and the pen's mark are already placed, and are drawn through the identity.
    Varyings out;
    out.position = place(float2(vertices[id].position) * transform.xy + transform.zw, viewport);
    out.colour = float4(vertices[id].colour) / 255.0;
    return out;
}

fragment float4 solid_fragment(Varyings in [[stage_in]]) {
    return in.colour;
}

// The same triangles, marking instead of colouring.
//
// A translucent stroke is filled from pieces that overlap by construction — a disc at every reading and a
// trapezoid between neighbours (see `note_format::ink::pieces_of`). Laid down one after another, a 35%
// highlighter composes to `1 - 0.65^n`, which for a point inside ten of them is 99%: the writing it was
// meant to mark is hidden. Marking first and colouring once is what keeps one stroke one layer.
//
// The fragment returns no colour at all. The pass is answered by whether a sample was written, and a
// fragment that returned one would be blended into the page — the opposite of marking without drawing.
struct Stencil { float4 position [[position]]; };

vertex Stencil stencil_vertex(uint id [[vertex_id]],
                              constant Vertex *vertices [[buffer(0)]],
                              constant float2 &viewport [[buffer(1)]],
                              constant float4 &transform [[buffer(2)]]) {
    Stencil out;
    out.position = place(float2(vertices[id].position) * transform.xy + transform.zw, viewport);
    return out;
}

fragment void stencil_fragment(Stencil in [[stage_in]]) {
    (void) in;
}

struct PageVertex { float2 position; float2 uv; };
struct PageVaryings { float4 position [[position]]; float2 uv; };

vertex PageVaryings page_vertex(uint id [[vertex_id]],
                                constant PageVertex *vertices [[buffer(0)]],
                                constant float2 &viewport [[buffer(1)]]) {
    PageVaryings out;
    out.position = place(vertices[id].position, viewport);
    out.uv = vertices[id].uv;
    return out;
}

fragment float4 page_fragment(PageVaryings in [[stage_in]],
                              texture2d<float> page [[texture(0)]],
                              sampler sample [[sampler(0)]],
                              constant uint &grayscale [[buffer(0)]]) {
    float4 pixel = page.sample(sample, in.uv);
    return grayscale != 0 ? float4(pixel.rrr, 1.0) : pixel;
}

// The ink layer already contains premultiplied colour. Keep each MSAA
// sample independent until the page, live stroke and pointer are composed.
fragment half4 ink_fragment(PageVaryings in [[stage_in]],
                            texture2d_ms<half, access::read> ink [[texture(0)]],
                            uint sample [[sample_id]]) {
    float2 size = float2(ink.get_width(), ink.get_height());
    return ink.read(uint2(in.uv * size), sample);
}

// Resolve just the four neighbours used by a moving view. The original
// samples stay intact for exact composition when the gesture stops.
static inline half4 resolved_ink(texture2d_ms<half, access::read> ink, uint2 p) {
    return (ink.read(p, 0) + ink.read(p, 1) + ink.read(p, 2) + ink.read(p, 3)) * 0.25h;
}

fragment half4 ink_preview(PageVaryings in [[stage_in]],
                           texture2d_ms<half, access::read> ink [[texture(0)]]) {
    float2 uv = in.uv * float2(ink.get_width(), ink.get_height()) - 0.5;
    uint2 p = uint2(uv);
    half2 f = half2(fract(uv));
    half4 top = mix(resolved_ink(ink, p), resolved_ink(ink, p + uint2(1, 0)), f.x);
    half4 bottom = mix(resolved_ink(ink, p + uint2(0, 1)), resolved_ink(ink, p + 1), f.x);
    return mix(top, bottom, f.y);
}

struct Stamp {
    packed_float2 centre;
    float radius;
    uchar4 colour;
    packed_float2 quad[4];
};

vertex Varyings stamp_vertex(uint id [[vertex_id]], uint instance [[instance_id]],
                             const device Stamp *stamps [[buffer(0)]],
                             constant float2 &viewport [[buffer(1)]],
                             constant float4 &transform [[buffer(2)]],
                             constant float2 *rim [[buffer(3)]]) {
    const device Stamp &stamp = stamps[instance];
    float2 p = float2(stamp.centre);
    if (id >= 10) {
        p = float2(stamp.quad[id - 10]);
    } else if (id != 0) {
        p += stamp.radius * rim[id - 1];
    }
    Varyings out;
    out.position = place(p * transform.xy + transform.zw, viewport);
    out.colour = float4(stamp.colour) / 255.0;
    return out;
}
