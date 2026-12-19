// Adapted from hodenbaer, skuza-oss/vodka#2460 (f04251504695), GPL-3.0.
// The Full pass makes one atlas decision per 8x8 tile. Its two Wave32
// halves can each be constant yet disagree. Combine their statistics
// before the tile writer tests uniformity or divides the moments by 64.
struct ShadowTileStats
{
    uint2 visibilityRange;
    uint2 classRange;
    float2 moments;
    float nearest;
};
groupshared ShadowTileStats shadowHalves[2];

ShadowTileStats shadow_tile_stats(uint halfIndex, uint visibility, uint rayClass, float value, float distanceRatio)
{
    ShadowTileStats part;
    part.visibilityRange = uint2(WaveActiveMin(visibility), WaveActiveMax(visibility));
    part.classRange = uint2(WaveActiveMin(rayClass), WaveActiveMax(rayClass));
    precise float squared = value * value;
    part.moments = WaveActiveSum(float2(value, squared));
    part.nearest = WaveActiveMin(distanceRatio);
    if (WaveIsFirstLane())
        shadowHalves[halfIndex] = part;
    GroupMemoryBarrierWithGroupSync();

    ShadowTileStats a = shadowHalves[0], b = shadowHalves[1];
    ShadowTileStats tile;
    tile.visibilityRange = uint2(min(a.visibilityRange.x, b.visibilityRange.x), max(a.visibilityRange.y, b.visibilityRange.y));
    tile.classRange = uint2(min(a.classRange.x, b.classRange.x), max(a.classRange.y, b.classRange.y));
    tile.moments = a.moments + b.moments;
    tile.nearest = min(a.nearest, b.nearest);
    return tile;
}

// The history flag also belongs to the whole tile. Do not clear the UAV
// while the other half may still be reading the previous frame's flags.
groupshared uint shadowVotes[2];

bool shadow_tile_any(uint halfIndex, bool condition)
{
    bool vote = WaveActiveAnyTrue(condition);
    if (WaveIsFirstLane())
        shadowVotes[halfIndex] = uint(vote);
    GroupMemoryBarrierWithGroupSync();
    return (shadowVotes[0] | shadowVotes[1]) != 0u;
}
