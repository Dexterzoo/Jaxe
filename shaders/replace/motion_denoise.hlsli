// Current-frame reconstruction for newly visible surfaces. Inspired by
// sanleesam's VODKA #3801 (bbbaa083, GPL-3.0). Never reproject a neighbour's
// history: a car can leave a moving shadow on otherwise stationary pavement.
static const int2 motionDirs[] = {
    int2(1,0), int2(-1,0), int2(0,1), int2(0,-1),
    int2(1,1), int2(-1,-1), int2(-1,1), int2(1,-1)
};

float motion_strength(uint2 pixel, float4 screen, float2 flow, float z, float2 exposure,
                      float2 camera, float4 previousDepth, float4 bilinear,
                      float4 weights, float4 ages, float mass, Texture2D<float4> depth,
                      Texture2D<float4> motion, SamplerState pointSampler, float2 mvScale,
                      Texture2D<float4> tileMask, bool useMask)
{
    // Use the incoming age. The roughness cap can hold a stationary pixel at one.
    float age = dot(weights, ages) / max(mass, 1e-6f);
    [branch] if (!(age < 5) || !(z > 0) || !isfinite(z) || !isfinite(mass) ||
                 !all(isfinite(exposure)) || any(exposure <= 0))
        return 0;

    // Partial as well as total loss of coverage from a nearer surface.
    float lost = dot(bilinear, float4((previousDepth > 0) & (previousDepth < z * 0.99f)));
    bool active = dot(flow, flow) >= 0.25f || (mass < 0.99f && lost > 0.05f);
    // The road can have zero velocity and valid history while a wheel moves
    // above it. Require both a foreground depth and relative motion. These
    // samples only enable the filter, never contribute their light.
    [branch] if (!active && mass > 0)
    {
        [loop] for (uint i = 0; i < 8; ++i)
        {
            int2 q = int2(pixel) + motionDirs[i] * 6;
            if (any(q < 0) || any(q >= int2(screen.xy))) continue;
            if (useMask && any((uint2(q) >> 4) != (pixel >> 4)) &&
                asuint(tileMask.Load(int3(q >> 4, 0)).x) != 0) continue;
            float d = depth.Load(int3(q, 0)).x;
            float nearZ = camera.x / ((camera.y + 1) - d);
            if (!(d > 0 && nearZ > 0 && nearZ < z * 0.99f)) continue;
            float2 mv = motion.SampleLevel(pointSampler, (q + 0.5f) * screen.zw, 0).xy;
            float2 delta = mvScale * mv * screen.xy - flow;
            if (dot(delta, delta) >= 1.0f) { active = true; break; }
        }
    }
    return active ? 0.9f * saturate(1.0f - age * 0.2f) : 0;
}

float3 motion_plane(float3 normal, float3 ray, float2 texel,
                    float4 camera, float4 basis, float3 vertical)
{
    float2 slope = float2(dot(normal, float3(camera.z, basis.y, vertical.x)),
                         -dot(normal, float3(camera.w, basis.z, vertical.y))) * (2 * texel);
    return float3(slope, dot(normal, ray));
}

bool motion_tap(uint2 pixel, int2 q, float2 extent, float z, float3 plane, float3 normal,
                uint surface, float2 camera, Texture2D<float4> depth, Texture2D<float4> normals,
                Texture2D<float4> material, Texture2D<float4> tileMask, bool useMask)
{
    if (any(q < 0) || any(q >= int2(extent))) return false;
    if (useMask && any((uint2(q) >> 4) != (pixel >> 4)) &&
        asuint(tileMask.Load(int3(q >> 4, 0)).x) != 0) return false;

    // Plane distance allows a receding road to span several depth slices.
    float d = depth.Load(int3(q, 0)).x;
    float zq = camera.x / ((camera.y + 1) - d);
    float dz = zq - z;
    if (!(d > 0 && abs(dz) < 0.08f * z &&
          abs(dz * plane.z + zq * dot(plane.xy, q - int2(pixel))) < 0.003f * z)) return false;

    uint flags = asuint(material.Load(int3(q, 0)).y);
    uint id = flags & 7;
    uint kind = (flags & 3) == 1 ? 1 : id == 2 ? 2 : (id == 3 || (flags & 64)) ? 3 : 0;
    if (kind != surface) return false;
    uint3 b = uint3(255 * normals.Load(int3(q, 0)).xyz);
    uint packed = b.x | (b.y << 8) | (b.z << 16);
    float3 n = decode_oct(mad(0.000488400517f, float2(packed & 4095, packed >> 12), -1.0f));
    return dot(n, normal) >= 0.94f;
}

float3 denoise_motion(float3 center, uint2 pixel, float2 extent, float strength,
                      float z, float3 plane, float3 normal, uint surface, float exposure,
                      float2 camera, Texture2D<float4> depth, Texture2D<float4> normals,
                      Texture2D<float4> material, Texture2D<float4> light,
                      Texture2D<float4> tileMask, bool useMask)
{
    [branch] if (!(strength > 0) || !all(isfinite(center))) return center;
    const float3 luma = float3(0.2126f, 0.7152f, 0.0722f);
    float y = dot(center, luma);
    float threshold = max(y * 0.15f, 0.0001f);
    float3 sum = 0, brightest = 0, darkest = 0;
    float high = -1, low = 1e30f;
    uint count = 0, brighter = 0, darker = 0;
    // A block of 3x3 noisy samples supports itself at radius one. Look
    // beyond it and preserve a feature that continues along the same ray.
    [loop] for (uint i = 0; i < 8; ++i)
    {
        int2 q = int2(pixel) + motionDirs[i] * 3;
        if (!motion_tap(pixel, q, extent, z, plane, normal, surface, camera,
                        depth, normals, material, tileMask, useMask)) continue;
        float3 c = light.Load(int3(q, 0)).xyz * exposure;
        if (!all(isfinite(c)) || any(c < 0)) continue;
        float lum = dot(c, luma);
        if (abs(lum - y) <= threshold)
        {
            int2 nearQ = int2(pixel) + motionDirs[i];
            if (motion_tap(pixel, nearQ, extent, z, plane, normal, surface, camera,
                           depth, normals, material, tileMask, useMask))
            {
                float3 nearC = light.Load(int3(nearQ, 0)).xyz * exposure;
                if (abs(dot(nearC, luma) - y) <= threshold) return center;
            }
        }
        if (lum > high) { high = lum; brightest = c; }
        if (lum < low)  { low = lum; darkest = c; }
        sum += c;
        count++;
        brighter += uint(lum > y + threshold);
        darker += uint(lum < y - threshold);
    }
    if (count < 6 || 4 * max(brighter, darker) < 3 * count || !all(isfinite(sum)))
        return center;
    float3 mean = max(0, (sum - brightest - darkest) / float(count - 2));
    return lerp(center, mean, strength);
}

// Each 6-5-5 texel is written by the even/even full-resolution pixel.
// Check that writer and keep the three channels independent. Require
// agreement from every accepted tap before replacing an isolated value.
float3 denoise_motion_half(float3 center, uint2 pixel, float2 extent, float strength,
                           float z, float3 plane, float3 normal, uint surface, float2 camera,
                           Texture2D<float4> depth, Texture2D<float4> normals,
                           Texture2D<float4> material, Texture2D<float4> light,
                           Texture2D<float4> tileMask, bool useMask)
{
    [branch] if (!(strength > 0)) return center;
    uint w, h;
    light.GetDimensions(w, h);
    float3 low = 1, high = 0, sum = 0;
    uint count = 0;
    [loop] for (uint i = 0; i < 8; ++i)
    {
        int2 q = int2(pixel) + motionDirs[i] * 2;
        if (any((uint2(q) >> 1) >= uint2(w, h))) continue;
        if (!motion_tap(pixel, q, extent, z, plane, normal, surface, camera,
                        depth, normals, material, tileMask, useMask)) continue;
        uint bits = asuint(light.Load(int3(q >> 1, 0)).x);
        float3 c = float3(bits & 63u, (bits >> 6) & 31u, (bits >> 11) & 31u) / float3(63, 31, 31);
        low = min(low, c);
        high = max(high, c);
        sum += c;
        count++;
    }
    if (count < 6) return center;
    bool3 isolated = (center < low - 0.125f) | (center > high + 0.125f);
    return select(isolated, lerp(center, (sum - low - high) / float(count - 2), strength), center);
}

#ifdef JAXE_SHADE_DENOISE
// Xiaohu's GI fill and despeckle passes inspired this test for dark outliers.
// Work on the current resolve inputs, before accumulation. A black texel can
// be a real contact shadow. Only repair it when FinalGather marked no probe.
float3 denoise_shade(float3 center, uint2 pixel, float2 extent, float z, float3 plane,
                     float3 normal, uint surface, float2 exposure, float2 camera,
                     bool specular, bool missing, Texture2D<float4> depth,
                     Texture2D<float4> normals, Texture2D<float4> material,
                     Texture2D<float4> light, Texture2D<float4> flags,
                     Texture2D<float4> tileMask, bool useMask)
{
    const float3 luma = float3(0.2126f, 0.7152f, 0.0722f);
    float y = dot(center, luma);
    [branch] if (!(z > 0) || !isfinite(z) || !all(isfinite(exposure)) || any(exposure <= 0) ||
                 !all(isfinite(center)) || any(center < 0) || (!missing && y == 0) ||
                 any(pixel < 3) || any(pixel + 3 >= extent))
        return center;

    // Opposite samples reject flat areas and edges before reading geometry.
    // Probe beyond a 3x3 cluster. Both sides must be substantially brighter.
    float limit = max(y * (specular ? 2.0f : 1.65f), 0.0001f);
    float3 left = light.Load(int3(pixel - uint2(3, 0), 0)).xyz * exposure.x;
    float3 right = light.Load(int3(pixel + uint2(3, 0), 0)).xyz * exposure.x;
    [branch] if (!(dot(left, luma) > limit && dot(right, luma) > limit)) return center;

    float3 sum = 0, darkest = 0, brightest = 0;
    float low = 1e30f, high = 0;
    uint count = 0;
    [loop] for (uint i = 0; i < 8; ++i)
    {
        int2 q = int2(pixel) + motionDirs[i] * 3;
        if (!motion_tap(pixel, q, extent, z, plane, normal, surface, camera,
                        depth, normals, material, tileMask, useMask)) continue;
        // A zero in a specular slot with no specular lobe is intentional.
        if (specular && !(asuint(flags.Load(int3(q, 0)).y) & 4u)) continue;
        float3 c = i == 0 ? right : i == 1 ? left : light.Load(int3(q, 0)).xyz * exposure.x;
        if (!all(isfinite(c)) || any(c < 0)) return center;
        float v = dot(c, luma);
        // Any supported direction vetoes the repair, including thin lines.
        if (!(v > limit)) return center;
        if (v < low) { low = v; darkest = c; }
        if (v > high) { high = v; brightest = c; }
        sum += c;
        count++;
    }
    if (count < 6 || high > 2.5f * low || !all(isfinite(sum))) return center;
    // A short contact line can end inside the outer ring. Keep it when
    // the nearby dark samples all lie on one axis, including its endpoints.
    // These taps only veto corrections. Never blend their light.
    uint axes = 0;
    [unroll] for (uint j = 0; j < 8; ++j)
    {
        int2 nearQ = int2(pixel) + motionDirs[j];
        float3 c = light.Load(int3(nearQ, 0)).xyz * exposure.x;
        if (dot(c, luma) <= limit) axes |= 1u << (j / 2);
    }
    if (countbits(axes) == 1) return center;
    float3 mean = max(0, (sum - brightest - darkest) / float(count - 2));
    return lerp(center, mean, missing ? 0.875f : specular ? 0.625f : 0.75f);
}
#endif
