# Streaming and submission experiments

All eleven experiments are **enabled by default** on eligible workloads. No launch settings are required. Hardware checks and existing feature overrides still apply.

To disable the group, set `JAXE_STREAM_WORK=0` and restart. A specific switch overrides the group. Set it to `0` to disable just that path or `1` to keep it enabled with the group off. Clear individual overrides when testing a full rollback. Remove all overrides and restart to restore the normal defaults.

| Switch | Where it runs and how it falls back |
| --- | --- |
| `JAXE_RECLAIM_TEXTURES` | Each frame inspects up to 32 placed objects. Only fully unmapped, unshared, CPU-filled copies can retire. Live descriptors, permanent borrows, pooled objects, twins, locks and host writes prevent reclamation. The next use recreates the copy. |
| `JAXE_COPY_FIRST_USE` | Fresh texture-event COPY batches can pass empty lists and unrelated folded barriers. A matching texture, a potential bindless reader, a refresh or an unbind forces publication. Pending batches also drain after two frames or at 32 batches on the next send. The allocator and source buffers stay alive through the graphics fence. Requires the dedicated texture queue. |
| `JAXE_DESCRIPTOR_RANGES` | Dynamic heaps with at least 4,096 usable slots hand out 64-slot ranges for requests up to 32 slots. Threads share 32 independently locked lanes. Under pressure the heap reclaims unused tails. Issued slots still retire with their lists. |
| `JAXE_STORAGE_LANES` | Enqueue stages requests, statuses and destination protection per DirectStorage queue. Submission, capacity waits, cancellation and completion still serialize with the scheduler. |
| `JAXE_UPLOAD_BUDGET` | Fresh texture events share a 32 MiB per-frame and 64 MiB outstanding COPY limit. A completed COPY fence returns outstanding credit. An over-limit drain uses graphics so required uploads still run. These limits apply only to dedicated texture COPY traffic. |
| `JAXE_BARRIER_BATCHES` | Consecutive single-texture barriers can join through COMMON when range, resource, access and full sync match. Global scopes, discard, undefined layouts and round trips stay separate. Enables list folding unless `JAXE_FOLD_BARRIER_LISTS=0`. |
| `JAXE_PAGE_SHARDS` and `JAXE_BATCH_ALIASES` | GPU page lookups use 16 shards with an epoch check during remaps. OS mapping changes keep their existing writer lock. Contiguous aliases share a protection call with individual retries on failure. The two switches are independent. |
| `JAXE_FRAME_GATE` | The first nonempty title submission after a native frame signal checks the oldest frame allowed by the existing flight depth. The normal presenter wait remains available. Requires native frame fences. |
| `JAXE_OVERLAP_OVERLAY` | While recording an eligible native frame copy, a worker prepares uploads for visible panels. The presenter joins it, rechecks the panel generation and records GPU commands in order. Readbacks, frame warp, composed output and unavailable workers use the existing path. |
| `JAXE_WC_AVX2` | The direct graphics feed checks its permanent GPU upload mapping once for write combining. On AVX2 CPUs, nonoverlapping writes of at least 64 KiB aligned to 64 bytes within that mapping use streaming stores. Temporary buffers, unverified mappings and short tails use the guarded scalar path. The first successful streaming write is logged. |
| `JAXE_BC7_PACKED` | On BMI2 and AVX2 CPUs the BC7 decoder can extract packed index bits and reconstruct 16 deltas together. `JAXE_BCPACK_SCALAR=1` disables the vector path and an explicit `JAXE_BCPACK_FAST=1` keeps library-first dispatch. |

## Validation before merging

Use matched release builds, the same save, 24 command-list workers, the same graphics settings and equivalent cache states. Changes to decoder sources can invalidate decoded data. Compare the normal launch and the disabled group against baseline, then isolate one experiment at a time. Check busy streets, rapid streaming, repeated traversal under VRAM pressure, a roomy control and a long session. Separate timing runs from captures.

Record FPS, frame-time percentiles through p99.9, 100 ms and 500 ms hitches, dropped draws, input response, peak and live memory, GPU faults and freezes. Check for missing textures, geometry, pedestrians and drivers, stale overlays, broken screenshots, resize problems and frame-generation regressions. Confirm actual activity at the consumer before attributing a timing difference to a switch.

The first deferred wait, deferred transition, COPY budget fallback, merged transition and retired placed texture emit log messages. An enabled switch alone does not establish that its workload ran.
