// Only a committed triangle has a readable triangle and instance record.
struct GatherTriangle
{
    bool hit;
    float rayT;
    bool frontFace;
    float2 barycentrics;
    uint instanceContribution;
    uint instanceIndex;
    uint geometryIndex;
    uint primitiveIndex;
};

#ifdef JAXE_VERIFY_GATHER
RWByteAddressBuffer gatherCounts : register(u252, space1);

// Each active lane contributes once. Combine lanes before the global atomic.
void CountGatherLanes(uint offset)
{
    uint lanes = WaveActiveCountBits(true);
    if (WaveIsFirstLane())
        gatherCounts.InterlockedAdd(GATHER_COUNTER_BYTE + offset, lanes);
}
#endif

// Keep the query flags chosen by the caller, including back-face culling.
template<typename Query>
GatherTriangle ReadGatherTriangle(inout Query query)
{
    GatherTriangle result = (GatherTriangle)0;
    result.hit = query.CommittedStatus() == COMMITTED_TRIANGLE_HIT;
    result.rayT = query.CommittedRayT();
    if (result.hit)
    {
        result.frontFace = query.CommittedTriangleFrontFace();
        result.barycentrics = query.CommittedTriangleBarycentrics();
        result.instanceContribution = query.CommittedInstanceContributionToHitGroupIndex();
        result.instanceIndex = query.CommittedInstanceIndex();
        result.geometryIndex = query.CommittedGeometryIndex();
        result.primitiveIndex = query.CommittedPrimitiveIndex();
#ifdef JAXE_VERIFY_GATHER
        CountGatherLanes(0u);
#endif
    }
#ifdef JAXE_VERIFY_GATHER
    else
    {
        CountGatherLanes(4u);
    }
#endif
    return result;
}
