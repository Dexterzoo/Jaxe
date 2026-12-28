# Older NVIDIA and Radeon graphics cards

Open **Play → Older graphics cards** on a supported PC. Start with **Auto**. You can still change individual settings, including the frame cap, resolution, upscaler and streaming budget. A green model card means the launcher recognized the adapter. The renderer checks the device Windows actually selected before it changes the shader path.

| Selection | What changes |
| --- | --- |
| Auto | Adds experimental GTX 1050–1080 and Vega 56/64 support. Existing Polaris and RX 5000 defaults continue to apply. |
| Experimental | Also tries updated Polaris shaders, a GTX 16 lighting fallback, adaptive streaming on eligible small cards and combined copies when GPU upload heaps are unavailable. |
| Off | Restores the behavior before this change. Previous Polaris and RX 5000 controls still work. Missing geometry or failure to start can return on hardware without native mesh support. |

Restart after changing the setting. The choice is saved on this PC and excluded from saved setups and portable settings. To override it for one run use `JAXE_LEGACY_GPU=auto`, `experimental` or `off`. The current engine also checks the hardware on direct launches. The generic profile bypasses the new automatic display choices. Hardware safety checks still run.

## What to expect

- The green detected card on Play shows **NVIDIA 4 GB** for a reported 4 GB GTX 1050, 1630, 1650 or RTX 3050 family GPU. Auto and Experimental use Series S, 720p, FSR Performance, textures two levels down, low volumetrics and low directional shadows. The launcher enables compact heaps unless overridden. Individual choices still apply. Select **Off** to disable these defaults. This experimental profile has no physical 4 GB gameplay results yet.
- On GTX 1050, 1060, 1070, 1080 (including Ti models) and Vega 56/64, automatic settings start with Series S and FSR Performance. The requested output is limited by the monitor and video memory. Below 6 GB the target is 720p, at 6–7 GB it is 936p and from 8 GB it is 1080p. Change the individual settings to override these choices.
- On eligible cards without mesh shaders the renderer runs the mesh work in compute, then reads the generated geometry with a vertex shader. This requires Shader Model 6.6. A fallback to legacy barriers requires a positive report of missing enhanced barriers and a usable command list. A failed feature query never enables the new emulation path.
- When the device supplies native barycentrics, the renderer uses them. Otherwise it reconstructs triangle weights for interpolation. Vega and experimental Polaris require a confirmed 64-lane-only device. They omit unsupported 32-lane shader requirements and filter incompatible replacement shaders.
- Missing inline ray queries use ray misses and compatible lighting replacements. The experimental GTX 1630, 1650 and 1660 path requires native mesh and barycentrics and a confirmed lack of DXR 1.1. It keeps native mesh rendering. Screen-space lighting cannot recover occluded or off-screen information.
- The current shader mode participates in the translation cache key. Driver pipelines use separate compatibility directories. Allow shader preparation to finish after changing modes or updating the engine.

### Memory and transfers

Mesh output begins at 64, 128 or 256 MiB according to capacity. The new mesh profiles check available working space at allocation time and can halve that size down to 32 MiB. The renderer uses more passes to cover a full indirect dispatch. This is separate from the NVIDIA shader warmup guard.

With **Experimental** and automatic memory management, eligible discrete cards up to 8 GiB start world streaming at up to 300 MiB per GiB, subject to the console and current memory budget. The existing controller can recover detail as space becomes available. The map and interface keep their small category budgets. This covers the legacy profiles above, RX 5000, qualifying RX 6000/7000 cards and the RTX 2060 and 3050. A manual streaming budget takes priority.

On eligible hardware that reports no D3D12 GPU upload heaps, Experimental can combine independent staged copies on the copy queue. The driver query is distinct from a BIOS ReBAR label. A failed query cannot enable this path. Overlapping copies stay separate. Use **GPU uploads → Off** or `JAXE_STAGED_UPLOAD_BATCH=0` to opt out.

## Hardware checks still needed

1. Confirm the green model and F1 family on the same physical GPU. Check the engine log for `experimental GPU compatibility` and the selected barrier, mesh, barycentric, wave and RT settings. With Experimental, check `experimental GPU memory and transfer policy` as well.
2. Finish shader preparation. Check a moving scene for missing cars, pedestrians and terrain, then inspect shadows, reflective surfaces and the map. Report any hang, crash or missing geometry with the GPU, VRAM, driver and Jaxe revision.
3. For comparisons use the same scene, route, warmed cache state, effective resolution and RT settings. Run uncapped with frame generation off and record rendered FPS, p95/p99 frame times, hitches and memory use. Compare Auto and Experimental independently. Do not equate reported GPU names or synthetic capability tests with physical hardware results.

## Design references

This extends Jaxe’s [Polaris](amd/polaris.md) and [RDNA1](amd/rdna1.md) backends, including the existing [Vodka-Legacy](https://github.com/cgz12345/vodka-legacy) translation work. [Coroq’s capability checks](https://git.gtahub.st/InternalEXE/coroq/src/tag/v1.5.1/engine/crates/coroq-gpu/src/pipeline/host/emulated.rs) and [AMER’s low-memory profiles](https://github.com/MorizBrasco/amer) informed the design. The memory limits and compute implementation are specific to Jaxe.
