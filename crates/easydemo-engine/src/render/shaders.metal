#include <metal_stdlib>
using namespace metal;

// Every draw is one axis-aligned quad in output pixel space.
struct Quad {
    float4 rect;     // x, y, w, h (output px, top-left origin)
    float4 color;    // tint / solid color (premultiplied not required)
    float4 params;   // x: corner radius, y: softness/blur, z: mode, w: opacity
    float4 uv;       // u0, v0, u1, v1 for textured modes
    float4 extra;    // mode-specific
    float4 extra2;   // mode-specific
    float2 viewport; // output size
    float2 _pad;
};

// Background description for the procedural wallpaper / gradient.
struct Bg {
    float4 c0;      // corner colors (tl, tr, bl, br) or gradient from/to
    float4 c1;
    float4 c2;
    float4 c3;
    float4 accent;
    float4 p;       // x: kind (0 wallpaper,1 gradient,2 color,3 image), y: angle (rad), z: wave, w: seed
};

struct VOut {
    float4 pos [[position]];
    float2 local;   // pixel position inside the quad
    float2 uv;
};

vertex VOut quad_vs(uint vid [[vertex_id]], constant Quad& q [[buffer(0)]]) {
    float2 corner = float2(vid & 1, vid >> 1);
    float2 p = q.rect.xy + corner * q.rect.zw;
    float2 ndc = float2(p.x / q.viewport.x * 2.0 - 1.0, 1.0 - p.y / q.viewport.y * 2.0);
    VOut o;
    o.pos = float4(ndc, 0.0, 1.0);
    o.local = corner * q.rect.zw;
    o.uv = mix(q.uv.xy, q.uv.zw, corner);
    return o;
}

// Signed distance to a rounded rect centered at origin with half-size b.
float sd_round_rect(float2 p, float2 b, float r) {
    float2 q = abs(p) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float hash21(float2 p) {
    p = fract(p * float2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float3 wallpaper(float2 uv, constant Bg& bg) {
    float wave = bg.p.z;
    // Domain-warped coordinates for soft flowing bands.
    float2 w = uv;
    w.x += 0.08 * wave * sin(uv.y * 5.0 + 1.3);
    w.y += 0.08 * wave * sin(uv.x * 4.0 + 0.7);
    float3 top = mix(bg.c0.rgb, bg.c1.rgb, smoothstep(0.0, 1.0, w.x));
    float3 bot = mix(bg.c2.rgb, bg.c3.rgb, smoothstep(0.0, 1.0, w.x));
    float3 col = mix(top, bot, smoothstep(0.0, 1.0, w.y));
    // Large glowing arcs.
    float2 c1 = float2(1.15, -0.25);
    float d1 = abs(length((uv - c1) * float2(1.0, 1.25)) - 0.95);
    float2 c2 = float2(-0.2, 1.2);
    float d2 = abs(length((uv - c2) * float2(1.2, 1.0)) - 0.85);
    float glow = exp(-d1 * 18.0) * 0.55 + exp(-d2 * 14.0) * 0.4;
    col = mix(col, bg.accent.rgb, clamp(glow * wave * 0.6, 0.0, 0.8));
    // Subtle vignette.
    float v = smoothstep(1.25, 0.35, length(uv - 0.5));
    col *= mix(0.82, 1.0, v);
    // Dither to avoid banding.
    col += (hash21(uv * 1000.0 + bg.p.w) - 0.5) / 255.0;
    return col;
}

fragment float4 background_fs(VOut in [[stage_in]], constant Quad& q [[buffer(0)]], constant Bg& bg [[buffer(1)]],
                              texture2d<float> img [[texture(0)]], sampler s [[sampler(0)]]) {
    float2 uv = in.local / q.rect.zw;
    float kind = bg.p.x;
    float3 col;
    if (kind < 0.5) {
        col = wallpaper(uv, bg);
    } else if (kind < 1.5) {
        float a = bg.p.y;
        float2 dir = float2(cos(a), sin(a));
        float t = dot(uv - 0.5, dir) / (abs(dir.x) + abs(dir.y)) + 0.5;
        col = mix(bg.c0.rgb, bg.c1.rgb, clamp(t, 0.0, 1.0));
        col += (hash21(uv * 1000.0) - 0.5) / 255.0;
    } else if (kind < 2.5) {
        col = bg.c0.rgb;
    } else {
        // cover-fit image; uv already provided by CPU
        col = img.sample(s, in.uv).rgb;
    }
    return float4(col, 1.0) * q.params.w;
}

// Soft drop shadow for a rounded rect. extra.xy = shadow offset, params.y = blur radius.
fragment float4 shadow_fs(VOut in [[stage_in]], constant Quad& q [[buffer(0)]]) {
    float2 center = q.rect.zw * 0.5 - q.extra.xy;
    float2 half_size = q.extra.zw * 0.5;
    float blur = max(q.params.y, 1.0);
    float d = sd_round_rect(in.local - center, half_size, q.params.x);
    float a = 1.0 - smoothstep(-blur, blur, d);
    a = a * a;
    return float4(0.0, 0.0, 0.0, a * q.color.a * q.params.w);
}

// Catmull-Rom upscaling (9 bilinear taps): keeps text crisp when zoomed in.
float3 sample_bicubic(texture2d<float> tex, sampler s, float2 uv, float2 size) {
    float2 pos = uv * size;
    float2 c = floor(pos - 0.5) + 0.5;
    float2 f = pos - c;
    float2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    float2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    float2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    float2 w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2;
    float2 xs[3] = { (c - 1.0) / size, (c + w2 / w12) / size, (c + 2.0) / size };
    float2 ws[3] = { w0, w12, w3 };
    float3 sum = 0.0;
    for (int j = 0; j < 3; j++) {
        for (int i = 0; i < 3; i++) {
            sum += tex.sample(s, float2(xs[i].x, xs[j].y), level(0.0)).rgb * ws[i].x * ws[j].y;
        }
    }
    return saturate(sum);
}

// Sharp at any scale: bicubic when enlarging, slightly sharpened mipmaps when shrinking.
float3 sample_sharp(texture2d<float> tex, sampler s, float2 uv) {
    float2 size = float2(tex.get_width(), tex.get_height());
    float texels = length(fwidth(uv * size)) * 0.7071;
    float3 small = tex.sample(s, uv, bias(-0.6)).rgb;
    return texels < 0.99 ? sample_bicubic(tex, s, uv, size) : small;
}

// The recorded screen: textured rounded rect with optional inset border.
fragment float4 screen_fs(VOut in [[stage_in]], constant Quad& q [[buffer(0)]],
                          texture2d<float> tex [[texture(0)]], sampler s [[sampler(0)]]) {
    float2 half_size = q.rect.zw * 0.5;
    float d = sd_round_rect(in.local - half_size, half_size, q.params.x);
    float aa = max(q.params.y, 0.75);
    float mask = 1.0 - smoothstep(-aa, aa, d);
    float4 c = float4(sample_sharp(tex, s, in.uv), 1.0);
    // Inset hairline.
    float inset = q.extra.x;
    if (inset > 0.0) {
        float w = q.extra.y;
        float band = 1.0 - smoothstep(0.0, w, abs(d + w * 0.5));
        c.rgb = mix(c.rgb, float3(1.0), band * inset * 0.35);
    }
    return float4(c.rgb, 1.0) * mask * q.params.w;
}

// Generic textured sprite (cursor), straight alpha.
fragment float4 sprite_fs(VOut in [[stage_in]], constant Quad& q [[buffer(0)]],
                          texture2d<float> tex [[texture(0)]], sampler s [[sampler(0)]]) {
    float4 c = tex.sample(s, in.uv);
    return float4(c.rgb * c.a, c.a) * q.params.w;
}

// Expanding click cue: a tinted disc with a ring. A soft dark halo and a light inner line keep it
// visible on any background. params: y = ring thickness, z = disc opacity, w = opacity.
fragment float4 ring_fs(VOut in [[stage_in]], constant Quad& q [[buffer(0)]]) {
    float th = q.params.y;
    float r = q.rect.z * 0.5 - th * 2.0;
    float d = length(in.local - q.rect.zw * 0.5) - r;   // < 0 inside the ring's center line
    float ring = 1.0 - smoothstep(th * 0.5 - 0.75, th * 0.5 + 0.75, abs(d));
    float line = (1.0 - smoothstep(th * 0.2, th * 0.45, abs(d + th * 0.75))) * 0.55;
    float halo = (1.0 - smoothstep(0.0, th * 1.5, max(d - th * 0.4, 0.0))) * step(0.0, d) * 0.22;
    float disc = (1.0 - smoothstep(-0.75, 0.75, d)) * q.params.z;
    // premultiplied, back to front: halo, disc, light line, ring
    float4 c = float4(0.0, 0.0, 0.0, halo);
    c = float4(q.color.rgb * disc, disc) + c * (1.0 - disc);
    c = float4(float3(line), line) + c * (1.0 - line);
    c = float4(q.color.rgb * ring, ring) + c * (1.0 - ring);
    return c * q.color.a * q.params.w;
}

// Camera bubble: textured shape with mask. params.x = radius (circle when >= half size).
fragment float4 camera_fs(VOut in [[stage_in]], constant Quad& q [[buffer(0)]],
                          texture2d<float> tex [[texture(0)]], sampler s [[sampler(0)]]) {
    float2 half_size = q.rect.zw * 0.5;
    float d = sd_round_rect(in.local - half_size, half_size, q.params.x);
    float mask = 1.0 - smoothstep(-0.75, 0.75, d);
    float4 c = tex.sample(s, in.uv);
    return float4(c.rgb, 1.0) * mask * q.params.w;
}

// ---- BGRA -> 4:2:0 full-range YCbCr (BT.601, matches GPUI's surface shader)
fragment float yuv_y_fs(VOut in [[stage_in]], texture2d<float> tex [[texture(0)]], sampler s [[sampler(0)]]) {
    float3 c = tex.sample(s, in.uv).rgb;
    return dot(c, float3(0.299, 0.587, 0.114));
}

fragment float2 yuv_c_fs(VOut in [[stage_in]], texture2d<float> tex [[texture(0)]], sampler s [[sampler(0)]]) {
    float3 c = tex.sample(s, in.uv).rgb;
    float y = dot(c, float3(0.299, 0.587, 0.114));
    return float2((c.b - y) / 1.772 + 0.5, (c.r - y) / 1.402 + 0.5);
}
