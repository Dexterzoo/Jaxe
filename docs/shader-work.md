# Shader work reductions

All five shader changes run by default where eligible. Set `JAXE_SHADER_WORK=0` and restart to disable them. Remove the override and restart to restore the default. The five [GPU work reductions](graphics-trials.md#gpu-work-reduction) are controlled separately. The first launch after a change can rebuild shaders and driver pipelines. Retain the original shader pack for comparisons.

## What changes

| Path | Eligibility and fallback |
| --- | --- |
| Pixel inputs | Only when the common-read pass changes code, derive channel masks from surviving DXIL loads. Retire unused trailing barycentric inputs. Preserve ordinary stage slots and component widths. Unknown evaluation operations keep the existing declaration. |
| Branch conditions | Reuse the original Boolean expression when it costs fewer decision nodes and depends only on variables still present. Otherwise use the existing decision tree. |
| Buffer reads | Lift an identical raw SRV read from two single-entry branch arms only if the operands dominate the branch and neither path crosses a memory or wave effect. Keep UAVs and path-dependent reads in place. |
| Group synchronization | A compute group exactly one declared wave wide can retain its shared-memory fence without a separate group rendezvous. Preserve UAV fences, partial groups, unknown wave widths, mesh stages and multi-wave groups. |
| Compute replacements | The build produces eight specialized kernels in `shader-replace/shader-work`. Native AMD RDNA with 32 and 64 lane support, standard heap limits and matching root parameters are required. Explicit replacements take precedence. Missing or incompatible kernels leave the normal shader in place. |

## Startup and cache reuse

With shader work disabled, the native translator uses the previous cache identity for the exact compatible source revisions. Unset and `1` are equivalent. Optimized translations use their own keys. Further source edits invalidate these aliases. The compatibility backend continues to key its full sources.

Eager compute preload with usage history keeps the original program for shaders absent from that history. It still prewarms them. A cache miss builds the original translation under its own key. If gameplay requests one, its saved usage makes it eligible for optimization on the next launch. The current session keeps the original program.

Opening and slow shaders, the eight specialized kernels and all previously used programs keep the optimized path. The policy leaves disabled preload, on-demand benchmarks, lazy scheduling, offline prewarming, compatibility devices, first runs without history and `JAXE_COMPUTE_ALL=1` alone. The startup log counts original translations selected in `speculative_original_compute`. This counter includes cache hits. It cannot measure time saved or the number of driver compilations avoided.

## Compute programs

| Hash | Operation |
| --- | --- |
| `fd46520032208bed` | Exposure histogram with invariant setup outside the pixel loop |
| `488b12f581b37bfc` | Disocclusion with a shared depth tile |
| `27eda70a9b51b1b7` | Irradiance probe filtering |
| `2809db6c31de483d` | Ray bin offsets with grouped counter updates |
| `4115dd63f99a09d7` | Previous vertex positions |
| `4a05640ec16718ad` | Per-vertex constraints |
| `889d32cc4e668148` | Strand constraints |
| `1ea7e2dbf731c8dc` | Strand simulation with packed direct dispatches |

The HLSL uses Jaxe's view table at t252, byte shifts at t253 and asset stride table at t255. Only the applied packed solver accepts a high-bit direct group count. Indirect work keeps the original group base. The last direct wave masks unused lanes. A normal dispatch resets the root word before the next operation.

Shader bin offsets (`8dd8d739047fe557`) use the normal translation. The loader ignores this kernel in older `shader-work` packs because overlapping ray-tracing bins caused a [bright band on shaded surfaces](https://github.com/JaxeMaster/Jaxe/issues/196#issuecomment-8123178684).

## Verification

Build with `cargo build --locked --release -p jaxe`. Run the following isolated check with a local created shader cache in `JAXE_TEST_SHADER_CACHE`, the generated shader pack in `JAXE_SHADER_REPLACE` and a matching DXIL validator in `JAXE_DXIL`. Run it with the switch unset, then with `0` and `1` on a compatible RDNA device.

```powershell
cargo test --locked -p jaxe-gpu --lib shader_replace::work_tests::shader_work_creates_nine_compute_pipelines_and_rejects_mismatches -- --exact --ignored --nocapture
```

Check pixel input declarations, conditional selects, common reads and an unaffected shader with `cargo test --locked -p jaxe-shader --test shader_work -- --include-ignored --nocapture`. The test translates the same inputs in fresh processes with the RX 9000 optimizer mask and compares DXC disassembly.

To check eager preload, use a copy of the pipeline directory with usage history, an opening record if available and both created shader and pipeline files. Point `JAXE_TEST_SHADER_CACHE` at its `created-shaders.bin` and use the matching replacement pack. In a separate shell, leave `JAXE_SHADER_WORK` unset and set `JAXE_LAZY_COMPUTE=0`, `JAXE_PACKED_SHADERS=0` and `JAXE_COMPUTE_ALL=0`. The test pins the RDNA 4 translation profile, creates a disposable translation cache and checks misses, hits and separation from the optimized path.

```powershell
cargo test --locked -p jaxe-gpu --features bench --lib pipeline::make::speculative_computes_keep_original_code_across_cache_misses_and_hits -- --exact --ignored --nocapture
```

The GPU test checks the eight replacements and the original shader bin offset pipeline. Run it with an older pack too to verify that the retired file stays inactive. It reads back the previous-position kernel with nonzero offsets and a partial group. Check gameplay separately for exposure transitions, fine motion, hair, lighting, ray bins and moving edges. Compare GPU milliseconds per delivered frame at equivalent throughput, frame-time tails, stability, upload activity and dropped draws. Confirm active hashes in the shader replacement log before attributing a change. Pipeline creation alone cannot establish visual parity or speed.

## Attribution

Based on ReVIctory development snapshot `97a29c8`. Zalthor contributed the compiler approaches in `0888714`, `496ffbb`, `99ad001` and `4c3d48c`, and the strand and vertex kernels in `c2f25cd`. The probe, disocclusion, exposure and counter kernels derive from zeex64's `2ca897f`, `5fcf8fb`, `2bc99c1`, `a9916c9` and `abb36ee`. The compiler passes use Jaxe's intermediate representation and existing optimizer selection.
