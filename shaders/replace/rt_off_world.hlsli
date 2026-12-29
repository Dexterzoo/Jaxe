// World-space sky irradiance is available even when a reflected ray
// leaves the viewport. It has no visibility for individual off-screen
// objects. Use it only for missing probes and upward rays.
struct WorldSky {
    float4 transform;
    float3 tint;
    float maxLod;
};

float3 world_light(Texture2D<float4> sky, SamplerState smp, WorldSky field,
                   float2 xy, float lod)
{
    float2 uv = mad(field.transform.zw, xy, field.transform.xy);
    if (any((asuint(float3(uv, lod)) & 0x7fffffffu) >= 0x7f800000u)
        || any(uv <= 0.0f) || any(uv >= 1.0f))
        return 0.0f;
    float3 rgb = sky.SampleLevel(smp, uv, clamp(lod, 0.0f, 8.0f)).xyz * field.tint;
    if (any((asuint(rgb) & 0x7fffffffu) >= 0x7f800000u))
        return 0.0f;
    rgb = max(rgb, 0.0f);
    float peak = max(rgb.x, max(rgb.y, rgb.z));
    float2 edge = min(uv, 1.0f - uv);
    return rgb * (0.05f / (0.05f + peak)) * saturate(32.0f * min(edge.x, edge.y));
}

float3 sky_reflection(Texture2D<float4> sky, SamplerState smp, WorldSky field,
                      float3 pos, float3 view, float3 normal, float roughSq)
{
    float3 reflected = reflect(view, normal);
    if (reflected.z <= 0.0f || dot(normal, view) >= 0.0f)
        return 0.0f;
    // Project towards the sky above the receiver. Bound the near-horizon
    // footprint, and take wider mip footprints for rough specular lobes.
    float2 sampleXY = pos.xy + reflected.xy * (8.0f / max(0.125f, reflected.z));
    return world_light(sky, smp, field, sampleXY, saturate(roughSq) * field.maxLod)
        * saturate(reflected.z * 4.0f);
}

// Front-to-back single scattering over the camera-to-receiver segment.
// Sample the world sky at each midpoint with height-dependent density.
// Preserve the original material lighting on a black or absent sky.
float3 sky_volume(Texture2D<float4> sky, SamplerState smp, WorldSky field,
                  float3 origin, float3 segment)
{
    float distance = length(segment);
    float reach = min(distance, 200.0f);
    float3 stepRay = segment * (reach / max(distance, 1.0e-5f) * 0.125f);
    float transmittance = 1.0f;
    float3 scattered = 0.0f;
    [loop] for (uint i = 0u; i < 8u; ++i) {
        float3 p = origin + (float(i) + 0.5f) * stepRay;
        float density = 0.0015f * exp(-max(0.0f, p.z) * 0.02f);
        float extinction = exp(-density * reach * 0.125f);
        float3 source = world_light(sky, smp, field, p.xy, field.maxLod);
        scattered += transmittance * (1.0f - extinction) * source;
        transmittance *= extinction;
    }
    return scattered;
}
