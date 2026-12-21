# Automatic Radeon and CPU settings

The current engine applies these rules at startup or when it encounters the affected work. Existing Play profiles need no edits. Selecting the older RX 6000 executable keeps its original behavior.

| Area | Automatic behavior | Control for a comparison |
| --- | --- | --- |
| Texture preparation | One background read at a time per address. Other addresses can proceed. A cancelled read returns its reservation once. Submission retains placement order. | Compare with the prior build. |
| Intel and other CPUs without SSE4a | With SSSE3 and CMPXCHG16B, eligible immediate EXTRQ and byte-aligned immediate INSERTQ sites use native instructions after the first exception. Sites crossing the atomic publication boundary and register forms keep using emulation. CPUs with SSE4a execute the original instructions. | `JAXE_CONSOLE_PATCH=1` keeps the zeroing loop optimization alone. Explicit masks retain their old meanings. Bit 4 selects field replacements. |
| RDNA2 hardware ray tracing | Order position copies before builds, allow at most four independent builds between barriers, and stage compacted sizes in local memory. Allocation failure falls back to mapped sizes. Newer cards retain their previous RT path. | `JAXE_RDNA2_RT_GUARD=0` |
| Road normals | Use explicit gradients when the exact road program and all four layer reads match. Only this program gets a new translation key. | `JAXE_ROAD_GRADIENTS=0` |
| Distant lights | Order compute writes before indirect draws using the distant window pixel shader. | `JAXE_WINDOW_BARRIER=0` |
| Flip pacing | Check 30 completed blocking flip intervals. With sustained short and long alternation, hold a short flip for up to 2 ms within the original timeout. A pause over 250 ms resets learning. Uncapped play, active generation, even origin pacing, the FSR swapchain and frame warp skip this controller. | `JAXE_ADAPTIVE_PACING=0` |

## Reading a drive

The standard launcher benchmark forces mods off after processing Extra. Custom runs keep their overrides. A viewport sample comes from the upscaler dispatch on the rendering thread. The next successful base present publishes the latest sample. This checks camera movement and route proximity. It cannot detect a frozen final image downstream of the upscaler.

The reporter samples roughly every 100 ms after the first five seconds. At least 90% of checks must see a fresh sample within 50 m of the route position. A camera moving less than 1 m while the player moves 25 m invalidates the run. Missing or unsupported viewport capture leaves the drive unscored for automatic CPU selection. See `tp-log.txt` for the route digest and camera result.

The default hitch trace includes inline buffer copy operations and bytes, texture copies, enhanced barriers, returned reservations, bytes read at drain, pending upload bytes when available, window waits and adaptive hold time. These measure work recorded between presents. They do not measure GPU execution time. Use `JAXE_FRAME_TRACE=1` for all intervals in a separate diagnostic capture, or `0` to disable tracing.

## References

The design follows investigations in [Vodka RC4](https://github.com/skuza-oss/vodka/releases/tag/v0.9.0-rc.4), including Nik1313132’s [upload accounting](https://github.com/skuza-oss/vodka/pull/4678), Noologos’s [Intel proposal](https://github.com/skuza-oss/vodka/pull/3929), MiB119’s flip pacing and rison1337’s [road shader work](https://github.com/skuza-oss/vodka/pull/1566). Timing, visual quality and hardware stability require separate comparisons on the affected configurations.
