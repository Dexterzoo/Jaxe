// SPDX-License-Identifier: GPL-3.0-or-later
// Adapted 2026-12-22 from the VIctory contributors' strong GI despeckle
// in @larpxiaohu's Xiaohu v3.4.3 (gi_fill.rs, DESPECKLE_SOURCE).
// https://github.com/larpxiaohu/xiaohu-launcher/blob/d19e17ee82c25038353219d004636a45b4acd735/crates/xiaohu-gpu/src/gi_fill.rs#L397-L484
// Use a separate output so adjacent groups always read the same input.

Texture2D<float3> radiance : register(t0);
Texture2D<float> depth : register(t1);
RWTexture2D<float3> result : register(u0);

groupshared float3 tile[16][16];
groupshared float luminance[16][16];
groupshared float sceneZ[16][16];

void despeckle(int cx, int cy, inout float3 center)
{
    float dc = sceneZ[cy][cx];
    float lc = luminance[cy][cx];
    if (!(dc > 0) || !isfinite(dc) || lc <= 0) return;

    float3 sum = 0;
    float weight = 0, light = 0;
    uint lit = 0;
    [loop] for (int dy = -3; dy <= 3; ++dy)
    {
        [loop] for (int dx = -3; dx <= 3; ++dx)
        {
            if (dx == 0 && dy == 0) continue;
            int x = cx + dx, y = cy + dy;
            float dq = sceneZ[y][x], lq = luminance[y][x];
            if (!(abs(dq - dc) <= 0.05 * dc) || lq <= 0) continue;
            float w = 1.0 / (1.0 + float(abs(dx) + abs(dy)));
            sum += tile[y][x] * w;
            light += lq * w;
            weight += w;
            lit++;
        }
    }
    if (lit < 6) return;
    float mean = light / weight;
    float dark = 0.6 * mean;
    if (lc < dark)
    {
        bool diagonals = luminance[cy-1][cx-1] < dark && luminance[cy-1][cx+1] < dark &&
                         luminance[cy+1][cx-1] < dark && luminance[cy+1][cx+1] < dark;
        bool axes = luminance[cy-1][cx] >= dark && luminance[cy+1][cx] >= dark &&
                    luminance[cy][cx-1] >= dark && luminance[cy][cx+1] >= dark;
        if (diagonals && axes) return;
        center = sum / weight;
    }
    else if (lc > 2.0 * mean) center = sum / weight;
    else if (lc < 0.9 * mean) center = lerp(center, sum / weight, 0.75);
}

[RootSignature("DescriptorTable(SRV(t0, numDescriptors=2), UAV(u0))")]
[numthreads(8, 8, 1)]
void main(uint3 group : SV_GroupID, uint3 local : SV_GroupThreadID,
          uint3 pos : SV_DispatchThreadID)
{
    uint width, height;
    radiance.GetDimensions(width, height);
    int2 base = int2(group.xy) * 8 - 4;
    for (uint i = local.y * 8 + local.x; i < 256; i += 64)
    {
        int2 q = base + int2(i % 16, i / 16);
        // Texture loads outside the image yield zero. Every lane must
        // participate in the barrier, including the last partial group.
        float3 v = radiance.Load(int3(q, 0));
        tile[i / 16][i % 16] = v;
        luminance[i / 16][i % 16] = all(v >= 0) && all(v < 65000)
            ? dot(v, float3(0.2126, 0.7152, 0.0722)) : 0;
        sceneZ[i / 16][i % 16] = depth.Load(int3(q, 0));
    }
    GroupMemoryBarrierWithGroupSync();
    if (pos.x >= width || pos.y >= height) return;

    // The whole scratch image is copied back, including skipped samples.
    int cx = int(local.x) + 4, cy = int(local.y) + 4;
    float3 center = tile[cy][cx];
    despeckle(cx, cy, center);
    result[pos.xy] = center;
}
