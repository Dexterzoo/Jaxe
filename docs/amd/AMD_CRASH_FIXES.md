# AMD amdxc64 crash fixes

## Scope

These fixes isolate known AMD shader compiler and GPU device-removal failures. They do not change rendering on NVIDIA or Intel cards.

## Crash families

- `0xc0000005` in `amdxc64.dll` during shader compilation.
- `DXGI_ERROR_DEVICE_REMOVED` with `0x887A0001`, `0x887A0005` or `0x887A0006`.
- Invalid `getDimensions` handle reads.
- RDNA 2 wrong heap-address reads.
- Breakable-glass prepass pipeline crashes.
- Tracked-workload and out-of-order command-list failures.

## Required safety rules

1. Workarounds are enabled by GPU vendor and generation.
2. A workaround must have a binary or source check before it is applied.
3. Missing patch bytes cause a fallback, never a guessed patch.
4. The shader cache is keyed with effective workaround options.
5. Device-removal diagnostics are reported but do not infer a GPU hardware defect automatically.

## Current implementation points

- `crates/jaxe-shader/src/emit/bitcode/opt.rs`: size-view handle / getDimensions crash isolation.
- `crates/jaxe-shader/src/emit/lower.rs`: RDNA 2 heap handling and AMD mesh/workaround rules.
- `crates/jaxe-gpu/src/pipeline/make.rs`: breakable-glass prepass crash workaround.
- `crates/jaxe-gpu/src/pipeline/blobs.rs`: amdxc64 pipeline blob/access diagnostics.
- `crates/jaxe-gpu/src/host.rs`: removed-device reporting and crash breadcrumbs.
- `crates/jaxe-gpu/src/minmax_watch.rs`: shader/option correlation after failures.

## Hardware validation matrix

| GPU | Required check |
|---|---|
| RX 6000 / RDNA 2 | heap first lane, byte offset views fallback, breakable glass |
| RX 7000 / RDNA 3 | mesh counts, float max/min, precompile, removed-device report |
| RX 9000 / RDNA 4 | wave32 mesh, ray tracing, precompile, removed-device report |

## Verification

- Start with a clean pipeline cache.
- Warm the pipeline cache and repeat the same scene.
- Run with the crash workaround disabled only in an isolated A/B copy.
- Capture `0x887A` and `amdxc64.dll` lines in `crashes.log`.
- Verify that `cargo test --locked -p jaxe-shader -p jaxe-gpu --lib` passes.

No gain is claimed unless the same scene passes repeatedly on the affected GPU.
