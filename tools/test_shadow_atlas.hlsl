// Compile as cs_6_6. Dispatch 12 groups with a 384-uint UAV at u0.
// Each lane stores 1 on success. Groups cycle through the tracer layouts.
#include "../shaders/replace/shadow_atlas_byte.hlsli"

RWStructuredBuffer<uint> results : register(u0);

[WaveSize(32)]
[numthreads(32, 1, 1)]
void main(uint3 group : SV_GroupID)
{
    uint lane = WaveGetLaneIndex();
    uint layout = group.x % 3u;
    uint scenario = group.x / 3u;
    // Half and FullAdaptive have one tile. Quarter interleaves its
    // tiles by row. Eighth has one tile for each row.
    uint row = lane / 8u;
    uint tile = row & ((1u << layout) - 1u);
    bool writer = lane == 8u * tile;
    uint value = 256u + 13u * tile + 7u;
    if (scenario == 1u && tile == 0u) value = 255u;
    if (scenario == 2u && tile == 1u) value = 0u;
    if (scenario == 3u && tile == 0u && writer)
    {
        results[group.x * 32u + lane] = 1u;
        return;
    }
    uint published = writer ? value : 0u;
    uint entry;
    if (layout == 0u) entry = shadow_atlas_slot(published, 0u, 1u);
    else if (layout == 1u) entry = shadow_atlas_slot(published, tile, 2u);
    else entry = shadow_atlas_slot(published, tile, 4u);
    uint expected = scenario == 3u && tile == 0u ? 0u : value;
    results[group.x * 32u + lane] = uint(entry == expected);
}
