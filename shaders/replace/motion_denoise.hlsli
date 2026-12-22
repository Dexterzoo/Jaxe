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
// The outer ring alone can't distinguish a small contact from an outlier.
// Keep it if the same surface was already this dark in the previous frame.
float3 keep_diffuse_contact(float3 raw, float3 filtered, float3 previous, bool missing)
{
    const float3 luma = float3(0.2126f, 0.7152f, 0.0722f);
    float y = dot(raw, luma);
    bool supported = !missing && y > 0 && abs(dot(previous, luma) - y) <= y * 0.15f;
    return supported && dot(filtered, luma) > y ? raw : filtered;
}

#ifdef JAXE_MOTION_DENOISE
// Isolated-outlier tests miss a group of bright and dark samples that
// support one another. Look for repeated crossings of the local mean
// on the same surface. A straight boundary crosses the ring twice.
float3 denoise_scatter(float3 center, uint2 pixel, float2 extent, float z, float3 plane,
                       float3 normal, uint surface, float2 exposure, float2 camera,
                       bool specular, Texture2D<float4> depth, Texture2D<float4> normals,
                       Texture2D<float4> material, Texture2D<float4> light,
                       Texture2D<float4> flags, Texture2D<float4> tileMask, bool useMask)
{
    const float3 luma = float3(0.2126f, 0.7152f, 0.0722f);
    float y = dot(center, luma);
    if (!(y > 0) || !isfinite(y) || any(center < 0) || any(pixel < 1) ||
        any(pixel + 1 >= extent) || !all(isfinite(exposure)) || any(exposure <= 0))
        return center;

    float3 sum = center;
    float4 axes, corners;
    [unroll] for (uint i = 0; i < 4; ++i)
    {
        float3 c = light.Load(int3(int2(pixel) + motionDirs[i], 0)).xyz * exposure.x;
        if (!all(isfinite(c)) || any(c < 0)) return center;
        axes[i] = dot(c, luma);
        sum += c;
    }
    [branch] if (!any(abs(axes - y) > 0.3f * max(axes, y))) return center;
    [unroll] for (uint j = 0; j < 4; ++j)
    {
        float3 c = light.Load(int3(int2(pixel) + motionDirs[j + 4], 0)).xyz * exposure.x;
        if (!all(isfinite(c)) || any(c < 0)) return center;
        corners[j] = dot(c, luma);
        sum += c;
    }
    float3 average = sum / 9;
    float mean = dot(average, luma);
    // Keep glints, isolated contacts and lines along an axis or diagonal.
    if (!isfinite(mean) || y > 3 * mean || any(max(axes, corners) > 3 * mean)) return center;
    bool4 a = axes > mean, b = corners > mean;
    // Pair each axial sample with the two diagonals next to it in motionDirs.
    float crossings = dot(float4(a != b.xzxy) + float4(a != b.wyzw), 1.0f);
    if (crossings < 4) return center;
    // Two dim reflection samples can pull down an otherwise clear road.
    // Require at least three samples on each side before mixing a lobe.
    float bright = dot(float4(a) + float4(b), 1.0f) + float(y > mean);
    if (specular && (bright < 3 || bright > 6)) return center;
    bool4 sameA = a == (y > mean), sameB = b == (y > mean);
    if ((!any(sameA) && (all(sameB.xy) || all(sameB.zw))) ||
        (!any(sameB) && (all(sameA.xy) || all(sameA.zw)))) return center;

    [loop] for (uint k = 0; k < 8; ++k)
    {
        int2 q = int2(pixel) + motionDirs[k];
        if (!motion_tap(pixel, q, extent, z, plane, normal, surface, camera,
                        depth, normals, material, tileMask, useMask)) return center;
        if (specular && !(asuint(flags.Load(int3(q, 0)).y) & 4u)) return center;
    }
    return average;
}

// A fresh surface can use the spatial estimate directly. Once temporal
// samples compensate for each other, replacing just the newest one can
// amplify noise. Limit only the remaining dark tail of the resolved light.
float3 limit_scattered_shadow(float3 resolved, float3 average)
{
    const float3 luma = float3(0.2126f, 0.7152f, 0.0722f);
    float y = dot(resolved, luma);
    float gap = dot(average, luma) - y;
    if (!(gap > 0 && y > 0)) return resolved;
    return lerp(resolved, average, saturate(0.3f * y / gap));
}

// Only a confirmed diffuse recovery can open the specular check. The four
// axial taps have already passed the geometry checks. Reflections can change
// independently, so require a valid lobe and their own brightness consensus.
float specular_trail_weight(float weight, float3 raw, float3 current, float3 previous,
                            uint2 pixel, float exposure, Texture2D<float4> light,
                            Texture2D<float4> flags)
{
    const float3 luma = float3(0.2126f, 0.7152f, 0.0722f);
    float y = dot(raw, luma);
    float old = dot(previous, luma);
    float loss = weight * (y - old);
    [branch] if (!(y > 0.0001f && isfinite(y) && old >= 0 &&
                   loss > 0.25f * y && all(current == raw))) return weight;
    float support = y;
    uint votes = 0;
    [loop] for (uint j = 0; j < 4; ++j)
    {
        int2 q = int2(pixel) + motionDirs[j] * 2;
        if (!(asuint(flags.Load(int3(q, 0)).y) & 4u)) return weight;
        float s = dot(light.Load(int3(q, 0)).xyz, luma) * exposure;
        if (!(s >= 0 && isfinite(s))) return weight;
        support += min(s, y);
        votes += uint(abs(s - y) <= 0.25f * y);
    }
    // Keep more history when the current reflection is brighter than
    // its surroundings. A single bright neighbour cannot raise the floor.
    if (votes < 3) return weight;
    float limit = (y - 0.94f * (support / 5)) / (y - old);
    return lerp(weight, min(weight, limit), smoothstep(0.25f, 0.5f, loss / y));
}

// Road geometry can reproject perfectly even when the object casting the
// shadow has left. Test for recovered light on the receiver itself.
float diffuse_trail_weight(float weight, float age, float4 historyGreen, bool4 validHistory,
                           float3 raw, float3 current, float3 previous,
                           uint2 pixel, float4 screen, float2 flow, float z, float3 plane,
                           float3 normal, uint surface, float exposure, float2 mvScale,
                           float4 cam8, float4 cam24, float3 cam40,
                           float4 r0, float4 r1, float4 r2, float4 r3,
                           Texture2D<float4> depth, Texture2D<float4> motion,
                           SamplerState pointSampler, Texture2D<float4> normals,
                           Texture2D<float4> material, Texture2D<float4> light,
                           Texture2D<float4> tileMask, bool useMask,
                           bool openRoad, out float3 recovered)
{
    recovered = 0;
    const float3 luma = float3(0.2126f, 0.7152f, 0.0722f);
    float inputY = dot(raw, luma);
    float now = dot(current, luma);
    float old = dot(previous, luma);
    // A speckle in shade can need both a current-frame repair and less
    // history. A repair alone is never evidence that a shadow has lifted.
    [branch] if (!(weight > 0.1f && inputY > 0.0001f && now >= inputY &&
                   old >= 0 && old < inputY * 0.85f &&
                   z > 0 && isfinite(z) && isfinite(now))) return weight;

    // The vehicle can already be beyond the search radius while the
    // pavement still has only a few frames of noisy history. Bound the
    // old contribution using fresh samples on the same road. Keep the
    // conservative minimum when wider reconstruction is unavailable.
    // Reuse the green gather to distinguish noisy history from a uniform
    // lighting change. No adjacent history colour enters the new estimate.
    float4 lows = select(validHistory, historyGreen, 1e30f);
    float4 highs = select(validHistory, historyGreen, 0.0f);
    float oldMin = min(min(lows.x, lows.y), min(lows.z, lows.w));
    float oldMax = max(max(highs.x, highs.y), max(highs.z, highs.w));
    [branch] if (age <= 5 && now == inputY && oldMin < 0.9f * oldMax)
    {
        // A single previous observation often belongs to a wheel contact.
        // Require two observations and a substantial gain in raw light.
        bool wide = openRoad && age >= 1.5f && old < 0.65f * inputY && all(current == raw);
        float low = inputY;
        uint rejected = 4;
        float3 sum = raw;
        [loop] for (uint j = 0; j < 4; ++j)
        {
            int2 q = int2(pixel) + motionDirs[j] * 2;
            if (!motion_tap(pixel, q, screen.xy, z, plane, normal, surface, cam8.xy,
                            depth, normals, material, tileMask, useMask)) return weight;
            float3 c = light.Load(int3(q, 0)).xyz;
            float y = dot(c, luma) * exposure;
            if (abs(y - inputY) <= 0.2f * inputY)
            {
                low = min(low, y);
                sum += c * exposure;
            }
            else
            {
                if (!wide || rejected != 4 || !(y > 0 && isfinite(y))) return weight;
                rejected = j;
            }
        }

        [branch] if (wide)
        {
            // Only overrule an isolated tap. A tire line can continue
            // towards the wheel, across the road or along a diagonal.
            if (rejected != 4)
            {
                int2 outlier = int2(pixel) + motionDirs[rejected] * 2;
                [loop] for (uint j = 0; j < 8; ++j)
                {
                    int2 q = outlier + motionDirs[j];
                    if (!motion_tap(pixel, q, screen.xy, z, plane, normal, surface, cam8.xy,
                                    depth, normals, material, tileMask, useMask)) return weight;
                    float y = dot(light.Load(int3(q, 0)).xyz, luma) * exposure;
                    if (!(abs(y - inputY) <= 0.2f * inputY)) return weight;
                }
            }

            // As in VODKA #3801, reconstruct from this frame only. Stay
            // within the depth tolerance on a receding road and exclude
            // outliers before averaging. A single bright point gets no vote.
            uint accepted = 0;
            [loop] for (uint k = 0; k < 4; ++k)
            {
                int2 q = int2(pixel) + motionDirs[k] * 6;
                if (!motion_tap(pixel, q, screen.xy, z, plane, normal, surface, cam8.xy,
                                depth, normals, material, tileMask, useMask)) continue;
                float3 c = light.Load(int3(q, 0)).xyz * exposure;
                if (!(abs(dot(c, luma) - inputY) <= 0.2f * inputY)) continue;
                sum += c;
                accepted++;
            }
            if (accepted >= 3)
            {
                float3 mean = sum / float(accepted + (rejected == 4 ? 5 : 4));
                recovered = lerp(raw, mean, 0.8f);
                float estimate = dot(recovered, luma);
                float floorY = 0.94f * min(inputY, estimate);
                return min(weight, (estimate - floorY) / (estimate - old));
            }
            if (rejected != 4) return weight;
        }
        return min(weight, (inputY - 0.94f * low) / (inputY - old));
    }
    if (old >= inputY * 0.75f) return weight;

    // The vectors point back to the previous frame. Require separation
    // relative to the receiver and subtract the foreground's own camera
    // motion too. Parallax past a parked vehicle can look like separation.
    bool departing = false;
    [loop] for (uint i = 0; i < 16; ++i)
    {
        int2 dir = motionDirs[i & 7];
        int2 offset = dir * (i < 8 ? 6 : 14);
        int2 q = int2(pixel) + offset;
        if (any(q < 0) || any(q >= int2(screen.xy))) continue;
        if (useMask && any((uint2(q) >> 4) != (pixel >> 4)) &&
            asuint(tileMask.Load(int3(q >> 4, 0)).x) != 0) continue;
        float d = depth.Load(int3(q, 0)).x;
        float nearZ = cam8.x / ((cam8.y + 1) - d);
        if (!(d > 0 && nearZ > 0 && nearZ < 0.99f * z)) continue;
        float2 uv = (q + 0.5f) * screen.zw;
        float2 mv = motion.SampleLevel(pointSampler, uv, 0).xy * mvScale;
        float2 delta = mv * screen.xy - flow;
        if (!(dot(delta, delta) >= 1 && dot(delta, dir) < -0.5f)) continue;
        float2 ndc = uv * float2(2, -2) + float2(-1, 1);
        float3 pos = (float3(cam8.z, cam24.y, cam40.x) * ndc.x +
                      float3(cam8.w, cam24.z, cam40.y) * ndc.y +
                      float3(cam24.x, cam24.w, cam40.z)) * nearZ;
        float3 clip = pos.x * r0.xyw + pos.y * r1.xyw + pos.z * r2.xyw + r3.xyw;
        if (!(clip.z > 1e-6f)) continue;
        float2 cameraUV = (clip.xy / clip.z) * float2(0.5f, -0.5f) + 0.5f;
        float2 objectFlow = (uv + mv - cameraUV) * screen.xy;
        if (dot(objectFlow, dir) < -0.5f) { departing = true; break; }
    }
    [branch] if (!departing) return weight;

    // For repaired pixels, check agreement beyond the original 3x3
    // cluster. These votes don't filter the corrected value a second time.
    bool repaired = now > inputY;
    uint votes = 0;
    [loop] for (uint j = 0; j < 8; ++j)
    {
        int2 q = int2(pixel) + motionDirs[j] * (repaired ? 3 : 2);
        if (!motion_tap(pixel, q, screen.xy, z, plane, normal, surface, cam8.xy,
                        depth, normals, material, tileMask, useMask)) continue;
        float y = dot(light.Load(int3(q, 0)).xyz, luma) * exposure;
        votes += uint(abs(y - now) <= 0.25f * now);
        if (votes >= 6)
            return lerp(weight, repaired ? 0.05f : 0.1f, saturate((0.75f - old / inputY) * 2));
    }
    return weight;
}
#endif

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
