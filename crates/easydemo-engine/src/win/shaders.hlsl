// The Metal shaders of the Mac version (../mac/shaders.metal), in the same order. Change both together.

// Every draw is one axis-aligned quad in output pixel space.
cbuffer QuadBuffer : register(b0) {
    float4 q_rect;     // x, y, w, h (output px, top-left origin)
    float4 q_color;    // tint / solid color
    float4 q_params;   // x: corner radius, y: softness/blur, z: mode, w: opacity
    float4 q_uv;       // u0, v0, u1, v1 for textured modes
    float4 q_extra;    // mode-specific
    float4 q_extra2;   // mode-specific
    float2 q_viewport; // output size
    float2 q_pad;
};

// Background description for the procedural wallpaper / gradient.
cbuffer BgBuffer : register(b1) {
    float4 bg_c0;      // corner colors (tl, tr, bl, br) or gradient from/to
    float4 bg_c1;
    float4 bg_c2;
    float4 bg_c3;
    float4 bg_accent;
    float4 bg_p;       // x: kind (0 wallpaper,1 gradient,2 color,3 image), y: angle (rad), z: wave, w: seed
};

cbuffer GradeBuffer : register(b2) {
    float4 g_a;        // exposure, fill, contrast, saturation
    float4 g_b;        // warmth, tint, fade, split
    float4 g_p;        // strength, sharpen, edge softness, use person mask
};

Texture2D<float4> tex : register(t0);
Texture2D<float4> tex1 : register(t1);
SamplerState s : register(s0);

struct VOut {
    float4 pos : SV_Position;
    float2 local : TEXCOORD0;   // pixel position inside the quad
    float2 uv : TEXCOORD1;
};

VOut quad_vs(uint vid : SV_VertexID) {
    float2 corner = float2(vid & 1, vid >> 1);
    float2 p = q_rect.xy + corner * q_rect.zw;
    VOut o;
    o.pos = float4(p.x / q_viewport.x * 2.0 - 1.0, 1.0 - p.y / q_viewport.y * 2.0, 0.0, 1.0);
    o.local = corner * q_rect.zw;
    o.uv = lerp(q_uv.xy, q_uv.zw, corner);
    return o;
}

float2 tex_size() {
    uint w, h;
    tex.GetDimensions(w, h);
    return float2(w, h);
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
    float len = k > 1e-4 ? k * pow(pow(m.x / max(k, 1e-4), n) + pow(m.y / max(k, 1e-4), n), 1.0 / n) : 0.0;
    return len + min(max(q.x, q.y), 0.0) - r;
}

float hash21(float2 p) {
    p = frac(p * float2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return frac(p.x * p.y);
}

float3 wallpaper(float2 uv) {
    float wave = bg_p.z;
    // Domain-warped coordinates for soft flowing bands.
    float2 w = uv;
    w.x += 0.08 * wave * sin(uv.y * 5.0 + 1.3);
    w.y += 0.08 * wave * sin(uv.x * 4.0 + 0.7);
    float3 top = lerp(bg_c0.rgb, bg_c1.rgb, smoothstep(0.0, 1.0, w.x));
    float3 bot = lerp(bg_c2.rgb, bg_c3.rgb, smoothstep(0.0, 1.0, w.x));
    float3 col = lerp(top, bot, smoothstep(0.0, 1.0, w.y));
    // Large glowing arcs.
    float2 c1 = float2(1.15, -0.25);
    float d1 = abs(length((uv - c1) * float2(1.0, 1.25)) - 0.95);
    float2 c2 = float2(-0.2, 1.2);
    float d2 = abs(length((uv - c2) * float2(1.2, 1.0)) - 0.85);
    float glow = exp(-d1 * 18.0) * 0.55 + exp(-d2 * 14.0) * 0.4;
    col = lerp(col, bg_accent.rgb, clamp(glow * wave * 0.6, 0.0, 0.8));
    // Subtle vignette.
    float v = smoothstep(1.25, 0.35, length(uv - 0.5));
    col *= lerp(0.82, 1.0, v);
    // Dither to avoid banding.
    col += (hash21(uv * 1000.0 + bg_p.w) - 0.5) / 255.0;
    return col;
}

float4 background_fs(VOut i) : SV_Target {
    float2 uv = i.local / q_rect.zw;
    float kind = bg_p.x;
    float3 image = tex.Sample(s, i.uv).rgb;
    float3 col;
    if (kind < 0.5) {
        col = wallpaper(uv);
    } else if (kind < 1.5) {
        float a = bg_p.y;
        float2 dir = float2(cos(a), sin(a));
        float t = dot(uv - 0.5, dir) / (abs(dir.x) + abs(dir.y)) + 0.5;
        col = lerp(bg_c0.rgb, bg_c1.rgb, clamp(t, 0.0, 1.0));
        col += (hash21(uv * 1000.0) - 0.5) / 255.0;
    } else if (kind < 2.5) {
        col = bg_c0.rgb;
    } else {
        // cover-fit image; uv already provided by CPU
        col = image;
    }
    return float4(col, 1.0) * q_params.w;
}

// Soft drop shadow for a rounded rect. extra.xy = shadow offset, params.y = blur radius.
float4 shadow_fs(VOut i) : SV_Target {
    float2 center = q_rect.zw * 0.5 - q_extra.xy;
    float2 half_size = q_extra.zw * 0.5;
    float blur = max(q_params.y, 1.0);
    float d = sd_squircle(i.local - center, half_size, q_params.x, max(q_params.z, 2.0));
    float a = 1.0 - smoothstep(-blur, blur, d);
    a = a * a;
    return float4(0.0, 0.0, 0.0, a * q_color.a * q_params.w);
}

// Catmull-Rom upscaling (9 bilinear taps): keeps text crisp when zoomed in.
float3 sample_bicubic(float2 uv, float2 size) {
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
    [unroll] for (int j = 0; j < 3; j++) {
        [unroll] for (int k = 0; k < 3; k++) {
            sum += tex.SampleLevel(s, float2(xs[k].x, xs[j].y), 0.0).rgb * ws[k].x * ws[j].y;
        }
    }
    return saturate(sum);
}

// Sharp at any scale: bicubic when enlarging, slightly sharpened mipmaps when shrinking.
float3 sample_sharp(float2 uv) {
    float2 size = tex_size();
    float texels = length(fwidth(uv * size)) * 0.7071;
    float3 shrunk = tex.SampleBias(s, uv, -0.6).rgb;
    float3 enlarged = sample_bicubic(uv, size);
    return texels < 0.99 ? enlarged : shrunk;
}

// The recorded screen: textured rounded rect with optional inset border.
// extra: x inset, y inset width, z corner radius of the recorded window itself (output px).
// extra2: texture rect this quad showed a moment ago, for motion blur.
float4 screen_fs(VOut i) : SV_Target {
    float2 half_size = q_rect.zw * 0.5;
    float d = sd_squircle(i.local - half_size, half_size, q_params.x, max(q_params.z, 2.0));
    float aa = max(q_params.y, 0.75);
    float mask = 1.0 - smoothstep(-aa, aa, d);
    if (q_extra.z > 0.0) {
        // The recorded window has black corners; hide them wherever they are in this view.
        float2 full = q_rect.zw / (q_uv.zw - q_uv.xy);
        float dc = sd_round_rect((i.uv - 0.5) * full, full * 0.5, q_extra.z);
        mask *= 1.0 - smoothstep(-aa, aa, dc);
    }
    float2 before = lerp(q_extra2.xy, q_extra2.zw, i.local / q_rect.zw);
    float2 move = before - i.uv;
    float2 size = tex_size();
    // Length of the trail in output pixels.
    float trail = length(move * q_rect.zw / (q_uv.zw - q_uv.xy));
    float3 rgb = sample_sharp(i.uv);
    if (trail >= 0.75) {
        int n = clamp(int(trail * 0.75) + 2, 4, 24);
        float lod = max(log2(length(move * size) / float(n)), 0.0);
        float jitter = hash21(i.pos.xy) - 0.5;
        rgb = 0.0;
        [loop] for (int k = 0; k < n; k++) {
            float2 uv = i.uv + move * ((float(k) + 0.5 + jitter) / float(n) - 0.5);
            rgb += tex.SampleLevel(s, clamp(uv, 0.0, 1.0), min(lod, 3.0)).rgb;
        }
        rgb /= float(n);
    }
    // Inset hairline.
    float inset = q_extra.x;
    if (inset > 0.0) {
        float w = q_extra.y;
        float band = 1.0 - smoothstep(0.0, w, abs(d + w * 0.5));
        rgb = lerp(rgb, float3(1.0, 1.0, 1.0), band * inset * 0.35);
    }
    return float4(rgb, 1.0) * mask * q_params.w;
}

// Generic textured sprite (cursor), straight alpha. extra.xy = motion trail in texture units.
float4 sprite_fs(VOut i) : SV_Target {
    float2 move = q_extra.xy;
    int n = dot(move, move) > 0.0 ? 16 : 1;
    float2 dx = ddx(i.uv), dy = ddy(i.uv);
    float4 sum = 0.0;
    [loop] for (int k = 0; k < n; k++) {
        float2 uv = i.uv - move * ((float(k) + 0.5) / float(n) - 0.5);
        if (all(uv >= 0.0) && all(uv <= 1.0)) {
            float4 c = tex.SampleGrad(s, uv, dx, dy);
            sum += float4(c.rgb * c.a, c.a);
        }
    }
    return sum / float(n) * q_params.w;
}

// Expanding click cue: a tinted disc with a ring. A soft dark halo and a light inner line keep it
// visible on any background. params: y = ring thickness, z = disc opacity, w = opacity.
float4 ring_fs(VOut i) : SV_Target {
    float th = q_params.y;
    float r = q_rect.z * 0.5 - th * 2.0;
    float d = length(i.local - q_rect.zw * 0.5) - r;   // < 0 inside the ring's center line
    float ring = 1.0 - smoothstep(th * 0.5 - 0.75, th * 0.5 + 0.75, abs(d));
    float inner = (1.0 - smoothstep(th * 0.2, th * 0.45, abs(d + th * 0.75))) * 0.55;
    float halo = (1.0 - smoothstep(0.0, th * 1.5, max(d - th * 0.4, 0.0))) * step(0.0, d) * 0.22;
    float disc = (1.0 - smoothstep(-0.75, 0.75, d)) * q_params.z;
    // premultiplied, back to front: halo, disc, light line, ring
    float4 c = float4(0.0, 0.0, 0.0, halo);
    c = float4(q_color.rgb * disc, disc) + c * (1.0 - disc);
    c = float4(inner, inner, inner, inner) + c * (1.0 - inner);
    c = float4(q_color.rgb * ring, ring) + c * (1.0 - ring);
    return c * q_color.a * q_params.w;
}

float luma(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }

float3 apply_look(float3 src) {
    // Light: exposure and white balance.
    float3 c = pow(max(src, 0.0), 2.2);
    float before = luma(c);
    c *= float3(1.0 + 0.28 * g_b.x + 0.08 * g_b.y, 1.0 - 0.10 * g_b.y, 1.0 - 0.30 * g_b.x + 0.08 * g_b.y);
    c *= before / max(luma(c), 1e-5);
    c *= exp2(g_a.x);
    c = c > 0.75 ? 1.0 - 0.25 * exp((0.75 - c) * 4.0) : c;   // soft shoulder instead of clipping
    c = pow(max(c, 0.0), 1.0 / 2.2);
    // Fill: raise dark parts, leave bright ones.
    float l = luma(c);
    float up = g_a.y * 2.4 * pow(1.0 - saturate(l), 3.0);
    c *= 1.0 + up;
    // Contrast.
    float k = g_a.z;
    float3 curve = c * c * (3.0 - 2.0 * c);
    c = k >= 0.0 ? lerp(c, curve, k) : lerp(c, 0.5 + (c - 0.5) * 0.5, -k);
    // Color.
    l = luma(c);
    c = l + (c - l) * (1.0 + g_a.w);
    c += g_b.w * (float3(-0.05, 0.01, 0.06) * pow(1.0 - saturate(l), 2.0) + float3(0.07, 0.02, -0.07) * saturate(l) * (1.0 - 0.6 * saturate(l)));
    c = lerp(c, c * 0.84 + 0.085, g_b.z);
    return lerp(src, saturate(c), g_p.x);
}

// Camera picture. params: x corner radius, y corner exponent, w opacity. tex1 = person mask.
float4 camera_fs(VOut i) : SV_Target {
    float2 half_size = q_rect.zw * 0.5;
    float d = sd_squircle(i.local - half_size, half_size, q_params.x, max(q_params.y, 2.0));
    float mask = 1.0 - smoothstep(-0.75, 0.75, d);
    if (g_p.w > 0.5) {
        // Average a small disc: hides the mask's low resolution and gives the soft edge.
        float soft = g_p.z;
        uint pw, ph;
        tex1.GetDimensions(pw, ph);
        float2 texel = 1.0 / float2(pw, ph);
        float r = 0.8 + 5.0 * soft;
        float m = tex1.SampleLevel(s, i.uv, 0.0).r;
        [unroll] for (int k = 0; k < 12; k++) {
            float a = 2.39996 * float(k);
            m += tex1.SampleLevel(s, i.uv + texel * r * sqrt((float(k) + 0.5) / 12.0) * float2(cos(a), sin(a)), 0.0).r;
        }
        m /= 13.0;
        float w = 0.12 + 0.3 * soft;
        mask = smoothstep(0.56 - w, 0.56 + w, m);
    }
    float3 c = sample_sharp(i.uv);
    float3 blurred = tex.SampleBias(s, i.uv, 2.0).rgb;
    if (g_p.y > 0.0) {
        c = saturate(c + (c - blurred) * g_p.y * 1.6);
    }
    c = apply_look(c);
    return float4(c, 1.0) * mask * q_params.w;
}

// ---- Video files hold YCbCr with less color detail (4:2:0). The Mac's video library does this part.
// params: x, y = weight of red and blue in the brightness, z = 1 for full range.

// tex = brightness, tex1 = color. The color belongs to the left one of two pixels.
float4 from_yuv_fs(VOut i) : SV_Target {
    float y = tex.SampleLevel(s, i.uv, 0.0).r;
    float2 c = tex1.SampleLevel(s, i.uv + float2(q_extra.x, 0.0), 0.0).rg;
    if (q_params.z < 0.5) {
        y = (y * 255.0 - 16.0) / 219.0;
        c = (c * 255.0 - 128.0) / 224.0;
    } else {
        c = (c * 255.0 - 128.0) / 255.0;
    }
    float kr = q_params.x, kb = q_params.y, kg = 1.0 - kr - kb;
    float r = y + 2.0 * (1.0 - kr) * c.y;
    float b = y + 2.0 * (1.0 - kb) * c.x;
    float g = (y - kr * r - kb * b) / kg;
    return float4(saturate(float3(r, g, b)), 1.0);
}

float4 to_y_fs(VOut i) : SV_Target {
    float3 c = tex.SampleLevel(s, i.uv, 0.0).rgb;
    float y = dot(c, float3(q_params.x, 1.0 - q_params.x - q_params.y, q_params.y));
    return float4((16.0 + 219.0 * y) / 255.0, 0.0, 0.0, 1.0);
}

float4 to_c_fs(VOut i) : SV_Target {
    // Around the left pixel of each pair: half of it and a quarter of each neighbor.
    float2 px = 1.0 / tex_size();
    float3 c = 0.5 * (tex.SampleLevel(s, i.uv - float2(px.x, 0.0), 0.0).rgb + tex.SampleLevel(s, i.uv, 0.0).rgb);
    float kr = q_params.x, kb = q_params.y;
    float y = dot(c, float3(kr, 1.0 - kr - kb, kb));
    float2 d = float2((c.b - y) / (2.0 * (1.0 - kb)), (c.r - y) / (2.0 * (1.0 - kr)));
    return float4((128.0 + 224.0 * d) / 255.0, 0.0, 1.0);
}
