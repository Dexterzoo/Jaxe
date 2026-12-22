# Radeon GPU hangs at ray binning (`6d7fe7745ab9c6d8`)

**23 December 2026. The cause remains unknown.** Three Radeon
captures on Jaxe 12.22.1 recorded `DXGI_ERROR_DEVICE_HUNG` (`0x887A0006`)
at the same indirect compute dispatch. This branch adds a targeted workaround
on top of the 12.22.4 acceleration structure changes. Whether it reduces
device loss in long sessions still needs testing.

## Automatic workaround

On native Windows, the [selected D3D12 adapter](../../crates/jaxe-gpu/src/host.rs)
enables the guard for AMD vendor `1002` and PCI device `7550` (Navi 48) or
`7590` (Navi 44). These IDs cover the reported RX 9070 XT and RX 9060 XT
and other models that share the same silicon. Other devices, unidentified
adapters and Wine use the original shader by default.

Set `JAXE_RAY_BINNING_GUARD=0` in Advanced variables and restart to disable
the workaround. Use `1` to test it on another card. Remove the variable or
set it to `auto` to restore automatic selection. In the log, find the
`shader replaced` line for `6d7fe7745ab9c6d8`. A path containing
`ray-binning-guard` confirms the guarded variant reached the pipeline.

All seven inline queries keep the positive maximum distance test. The
guarded variant also requires finite origin and direction components and
at least one nonzero direction component. Invalid inputs take the existing
miss path. Axis-aligned rays such as `(0, 0, 1)` still pass. No epsilon,
normalization, forced opacity, dispatch clamp or new GPU pass is involved.

The [build](../../apps/jaxe/build.rs) places a second DXIL file under the
first 16 hexadecimal digits of the base DXIL's BLAKE3 hash. The
[loader](../../crates/jaxe-gpu/src/shader_replace.rs) checks the selected
pack, shader stage, container digest and resource bindings, then reuses
the base structure views. A missing or incompatible variant leaves the
base replacement in place, including in older packs. Replacement happens
after translation cache lookup. The [compute pipeline key](../../crates/jaxe-gpu/src/pipeline/host.rs)
includes the selected bytecode, so switching variants needs no cache wipe.

## What the captures show

The [shader table](../../crates/jaxe-gpu/src/bvh.rs) names the program
`RaytraceVBuffer_RayBinning_ShaderBinning_Mixed_WithFar`. It traces reflection
rays and records hit details for material shading. Device Removed Extended
Data (DRED) identifies where GPU progress stopped. Earlier work, the dispatch
arguments and the structures the shader reads can all affect that point.

| GPU | Frame | DRED command / list length | Evidence |
|---|---:|---:|---|
| RX 9070 XT | 46,422 | 115 / 263 | [Jaxe #3, first capture](https://github.com/JaxeMaster/Jaxe/issues/3#issuecomment-7940574034) |
| RX 9060 XT | 69,183 | 109 / 258 | [Jaxe #3, second capture](https://github.com/JaxeMaster/Jaxe/issues/3#issuecomment-7946867854) |
| RX 9070 XT | 44,103 | 114 / 267 | [Jaxe #3, third capture](https://github.com/JaxeMaster/Jaxe/issues/3#issuecomment-7964151255) |

After removing repeat uploads and runs on older engines, the 12.22.1–12.22.3
sample contained 34 GPU hangs. Of those, 27 lacked breadcrumbs. Only the
three above identified this dispatch as the stop. In the
first two, the primary gather shader `3592426e3e9142d8` was two commands
later. Record the actual stop when grouping new reports. A nearby occurrence
of either hash is insufficient. The sample predates 12.22.4.

## Release baseline through 12.22.4

The Windows [12.22.1](https://github.com/JaxeMaster/Jaxe/releases/tag/v2026.12.22.1),
[12.22.2](https://github.com/JaxeMaster/Jaxe/releases/tag/v2026.12.22.2),
[12.22.3](https://github.com/JaxeMaster/Jaxe/releases/tag/v2026.12.22.3)
and [12.22.4](https://github.com/JaxeMaster/Jaxe/releases/tag/v2026.12.22.4)
packages contain identical `.compute.dxil` and `.compute.views` files for this
hash. Each archive matched its published SHA-256. The compiled shader is
64,044 bytes with SHA-256 `23c018eac2d0d7bf45c9e1e36e3fbd191e9de69695c1a49bd7681e12c6eaf94c`.

- The [replacement shader](../../shaders/replace/6d7fe7745ab9c6d8.compute.hlsl)
  has seven inline ray queries across [three structure views](../../shaders/replace/6d7fe7745ab9c6d8.compute.views).
  All seven check for positive maximum distance and reject NaN origins and
  directions. They use the game's candidate limit and check for a committed
  triangle before reading hit details. The compiled DXIL retains those checks.
  The input checks still allow infinite components and an all-zero direction.
- The [AMD guard](https://github.com/JaxeMaster/Jaxe/pull/85) skips a dispatch
  if a nonzero address in live structure memory has no built top level.
  Null and unrelated addresses retain the empty fallback. The
  [indirect mesh guard](https://github.com/JaxeMaster/Jaxe/blob/v2026.12.22.4/crates/jaxe-gpu/src/draw.rs#L9321-L9333)
  only covers mesh work. It does not validate this compute dispatch's group counts.
- **12.22.4** includes [#569](https://github.com/JaxeMaster/Jaxe/pull/569).
  Radeon now rebuilds top-level acceleration structures (TLAS) and checks
  bottom-level (BLAS) refit compatibility. [#576](https://github.com/JaxeMaster/Jaxe/pull/576)
  also enabled eligible static BLAS reuse. Comparing releases alone cannot
  isolate either change.

## What other projects tried

| Evidence | Intervention and limits |
|---|---|
| [Larp, RX 9060 XT](https://git.larpcity.xyz/larpcity/larp/issues/5416#issuecomment-66499) | The same shader stopped at 115 / 266. A tester added checks for infinite components and zero-length directions across 40 shaders. Four sessions totaling about an hour ran clean. Longer clean stretches had occurred before the change. |
| [Vicity, RX 9070 XT](https://github.com/saka-at/vicity/issues/159) | The same indirect dispatch stalled without a recorded page fault. Investigators proposed capturing and clamping group counts. The hang remained intermittent and the cause unresolved. |
| [Clancy, RX 9070 XT](https://github.com/ka1qux/clancy-larp/issues/1540#issuecomment-7878709858) and [RX 6600](https://github.com/ka1qux/clancy-larp/issues/1421#issuecomment-7878590790) | Maintainers identified this hash in earlier captures and requested DRED retests. Their [hit checks for 13 shaders](https://github.com/ka1qux/clancy-larp/commit/91ce41e69f8cd6a9802a33fe4923c1e276f445f5) left this shader unchanged. |
| [Larp, RTX 4080](https://git.larpcity.xyz/larpcity/larp/issues/486#issuecomment-1499) | A tester isolated this shader among nine programs and avoided a repeatable hang by treating all triangles as opaque. This changes how rays interact with glass, fences and foliage. Radeon behavior remains unverified. |
| [Vodka, RX 9070 XT](https://git.gtahub.st/github/skuza-oss--vodka/pulls/3699) | The stop was in **primary gather** (`3592426e3e9142d8`). The branch addressed empty top levels and hit reads on misses. The reporter saw seven losses in seven baseline entries and none in four branch entries. Jaxe already [guards gather triangle reads](../../shaders/replace/gather_triangle.hlsli). |

## Verification and follow-up

1. Reproduce on the same save, route, driver, resolution, ray tracing settings
   and cache state with `JAXE_D3D12_DRED=1`. Record attempts, time in scene,
   actual engine and shader hashes, page faults and the partially completed
   command list. Compare automatic selection with `JAXE_RAY_BINNING_GUARD=0`
   on the same binary. Keep TLAS and static BLAS reuse settings fixed.
2. After building Jaxe, run `python -B tools/test_ray_query_guards.py target/shader-replace --dxc "$env:DXC"`
   in PowerShell with DXC configured. Check both variants, all seven query
   sites and the existing hit guards. Set `$env:JAXE_TEST_SHADER_PACK = (Resolve-Path target).Path`
   and run `cargo test --locked -p jaxe-gpu --lib -- shader_replace::ray_binning_variant_keeps_all_views_and_requires_matching_base_and_bindings --exact --ignored`
   to check the packaged files. Confirm the test actually ran.
3. If the stop recurs, capture the three indirect group counts. Compare them
   with successful runs of the same view before testing a clamp. A valid
   buffer address alone tells us nothing about the values it contains.
4. Reserve forced opacity for isolation. Check glass, fences, foliage and
   interior lighting against the same camera view. Record visual changes,
   frame-time tails and failures separately. A short clean run cannot establish
   that an intermittent hang is fixed.
