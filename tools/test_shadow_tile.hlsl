// Compile as cs_6_6. Dispatch (4, 1, 1) with 16 float4s at u0.
// Each wave writes two float4s. The second starts with a pass flag.
// Expect all eight flags to be 1. No game resources are needed.
#include "../shaders/replace/shadow_tile.hlsli"

RWStructuredBuffer<float4> results : register(u0);
groupshared uint nextWave;

[WaveSize(32)]
[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint thread : SV_GroupIndex)
{
    if (thread == 0)
        nextWave = 0;
    GroupMemoryBarrierWithGroupSync();
    uint index = 0;
    if (WaveIsFirstLane())
        InterlockedAdd(nextWave, 1, index);
    uint wave = WaveReadLaneFirst(index);

    // Dark, bright, opposed halves, and alternating pixels in each half.
    bool split = group.x == 2;
    bool lit = group.x == 1 || (split && wave == 1)
        || (group.x == 3 && (WaveGetLaneIndex() & 1u) != 0);
    bool history = shadow_tile_any(wave, split && wave == 1 && WaveGetLaneIndex() == 31);
    ShadowTileStats tile = shadow_tile_stats(wave, lit ? 255 : 0,
        split && wave == 0 ? 3 : 2, lit ? 1.0f : 0.0f, split && wave == 1 ? 3.0f : 7.0f);

    float mean = group.x == 0 ? 0.0f : group.x == 1 ? 1.0f : 0.5f;
    float2 moments = tile.moments / 64.0f;
    bool sameVisibility = tile.visibilityRange.x == tile.visibilityRange.y;
    bool sameClass = tile.classRange.x == tile.classRange.y;
    bool pass = all(moments == mean) && sameVisibility == (group.x < 2)
        && sameClass == !split && history == split && tile.classRange.x == 2
        && tile.nearest == (split ? 3.0f : 7.0f);
    if (WaveIsFirstLane())
    {
        uint slot = 4 * group.x + 2 * wave;
        results[slot] = float4(moments, sameVisibility, sameClass);
        results[slot + 1] = float4(pass, history, tile.nearest, tile.classRange.x);
    }
}
