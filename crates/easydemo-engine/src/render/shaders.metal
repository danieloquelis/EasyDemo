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

// Rounded rect whose corners follow a superellipse. n = 2 gives circular arcs, higher values give
// the "squircle" with continuous curvature.
float sd_squircle(float2 p, float2 b, float r, float n) {
    float2 q = abs(p) - b + r;
    float2 m = max(q, 0.0);
    float k = max(m.x, m.y);
    float len = k > 1e-4 ? k * pow(pow(m.x / k, n) + pow(m.y / k, n), 1.0 / n) : 0.0;
    return len + min(max(q.x, q.y), 0.0) - r;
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
    float d = sd_squircle(in.local - center, half_size, q.params.x, max(q.params.z, 2.0));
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
// extra: x inset, y inset width, z corner radius of the recorded window itself (output px).
// extra2: texture rect this quad showed a moment ago, for motion blur.
fragment float4 screen_fs(VOut in [[stage_in]], constant Quad& q [[buffer(0)]],
                          texture2d<float> tex [[texture(0)]], sampler s [[sampler(0)]]) {
    float2 half_size = q.rect.zw * 0.5;
    float d = sd_squircle(in.local - half_size, half_size, q.params.x, max(q.params.z, 2.0));
    float aa = max(q.params.y, 0.75);
    float mask = 1.0 - smoothstep(-aa, aa, d);
    if (q.extra.z > 0.0) {
        // The recorded window has black corners; hide them wherever they are in this view.
        float2 full = q.rect.zw / (q.uv.zw - q.uv.xy);
        float dc = sd_round_rect((in.uv - 0.5) * full, full * 0.5, q.extra.z);
        mask *= 1.0 - smoothstep(-aa, aa, dc);
    }
    float2 before = mix(q.extra2.xy, q.extra2.zw, in.local / q.rect.zw);
    float2 move = before - in.uv;
    float2 size = float2(tex.get_width(), tex.get_height());
    // Length of the trail in output pixels.
    float trail = length(move * q.rect.zw / (q.uv.zw - q.uv.xy));
    float3 rgb;
    if (trail < 0.75) {
        rgb = sample_sharp(tex, s, in.uv);
    } else {
        int n = clamp(int(trail * 0.75) + 2, 4, 24);
        float lod = max(log2(length(move * size) / float(n)), 0.0);
        float jitter = hash21(in.pos.xy) - 0.5;
        rgb = 0.0;
        for (int i = 0; i < n; i++) {
            float2 uv = in.uv + move * ((float(i) + 0.5 + jitter) / float(n) - 0.5);
            rgb += tex.sample(s, clamp(uv, 0.0, 1.0), level(min(lod, 3.0))).rgb;
        }
        rgb /= float(n);
    }
    // Inset hairline.
    float inset = q.extra.x;
    if (inset > 0.0) {
        float w = q.extra.y;
        float band = 1.0 - smoothstep(0.0, w, abs(d + w * 0.5));
        rgb = mix(rgb, float3(1.0), band * inset * 0.35);
    }
    return float4(rgb, 1.0) * mask * q.params.w;
}

// Generic textured sprite (cursor), straight alpha. extra.xy = motion trail in texture units.
fragment float4 sprite_fs(VOut in [[stage_in]], constant Quad& q [[buffer(0)]],
                          texture2d<float> tex [[texture(0)]], sampler s [[sampler(0)]]) {
    float2 move = q.extra.xy;
    int n = dot(move, move) > 0.0 ? 16 : 1;
    float4 sum = 0.0;
    for (int i = 0; i < n; i++) {
        float2 uv = in.uv - move * ((float(i) + 0.5) / float(n) - 0.5);
        if (all(uv >= 0.0) && all(uv <= 1.0)) {
            float4 c = tex.sample(s, uv);
            sum += float4(c.rgb * c.a, c.a);
        }
    }
    return sum / float(n) * q.params.w;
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

struct Grade {
    float4 a;   // exposure, fill, contrast, saturation
    float4 b;   // warmth, tint, fade, split
    float4 p;   // strength, sharpen, edge softness, use person mask
};

float luma(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }

float3 apply_look(float3 src, constant Grade& g) {
    // Light: exposure and white balance.
    float3 c = pow(max(src, 0.0), 2.2);
    float before = luma(c);
    c *= float3(1.0 + 0.28 * g.b.x + 0.08 * g.b.y, 1.0 - 0.10 * g.b.y, 1.0 - 0.30 * g.b.x + 0.08 * g.b.y);
    c *= before / max(luma(c), 1e-5);
    c *= exp2(g.a.x);
    c = select(c, 1.0 - 0.25 * exp((0.75 - c) * 4.0), c > 0.75);   // soft shoulder instead of clipping
    c = pow(max(c, 0.0), 1.0 / 2.2);
    // Fill: raise dark parts, leave bright ones.
    float l = luma(c);
    float up = g.a.y * 2.4 * pow(1.0 - saturate(l), 3.0);
    c *= 1.0 + up;
    // Contrast.
    float k = g.a.z;
    float3 curve = c * c * (3.0 - 2.0 * c);
    c = k >= 0.0 ? mix(c, curve, k) : mix(c, 0.5 + (c - 0.5) * 0.5, -k);
    // Color.
    l = luma(c);
    c = l + (c - l) * (1.0 + g.a.w);
    c += g.b.w * (float3(-0.05, 0.01, 0.06) * pow(1.0 - saturate(l), 2.0) + float3(0.07, 0.02, -0.07) * saturate(l) * (1.0 - 0.6 * saturate(l)));
    c = mix(c, c * 0.84 + 0.085, g.b.z);
    return mix(src, saturate(c), g.p.x);
}

// Camera picture. params: x corner radius, y corner exponent, w opacity. texture 1 = person mask.
fragment float4 camera_fs(VOut in [[stage_in]], constant Quad& q [[buffer(0)]], constant Grade& g [[buffer(1)]],
                          texture2d<float> tex [[texture(0)]], texture2d<float> person [[texture(1)]],
                          sampler s [[sampler(0)]]) {
    float2 half_size = q.rect.zw * 0.5;
    float d = sd_squircle(in.local - half_size, half_size, q.params.x, max(q.params.y, 2.0));
    float mask = 1.0 - smoothstep(-0.75, 0.75, d);
    if (g.p.w > 0.5) {
        // Average a small disc: hides the mask's low resolution and gives the soft edge.
        float soft = g.p.z;
        float2 texel = 1.0 / float2(person.get_width(), person.get_height());
        float r = 0.8 + 5.0 * soft;
        float m = person.sample(s, in.uv).r;
        for (int i = 0; i < 12; i++) {
            float a = 2.39996 * float(i);
            m += person.sample(s, in.uv + texel * r * sqrt((float(i) + 0.5) / 12.0) * float2(cos(a), sin(a))).r;
        }
        m /= 13.0;
        float w = 0.12 + 0.3 * soft;
        mask = smoothstep(0.56 - w, 0.56 + w, m);
    }
    float3 c = sample_sharp(tex, s, in.uv);
    if (g.p.y > 0.0) {
        c = saturate(c + (c - tex.sample(s, in.uv, bias(2.0)).rgb) * g.p.y * 1.6);
    }
    c = apply_look(c, g);
    return float4(c, 1.0) * mask * q.params.w;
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
