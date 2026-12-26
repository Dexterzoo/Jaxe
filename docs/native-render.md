# Native draw and compute recording

This experimental path takes the idea of replacing engine draw functions from the [Hustler PC renderer](https://git.gtahub.st/skodar/CoinTosser/src/commit/9defafee4e0b46765a5570410f801e10ba3e9fa3/docs/PC_RENDER.md). It uses Jaxe's D3D12 backend, resource lifetimes and shader caches. It has no dependency on another renderer or its game data.

## Startup and rollback

Jaxe selects workers with callbacks by default for supported builds on all GPU profiles with enhanced barriers and recorded lists. Set `JAXE_NATIVE_RENDER=0` in the launcher's Advanced switches or in the environment for a direct engine launch, then restart to restore original recording. Remove the override and restart to use the default. The game executable stays unchanged on disk.

| JAXE_NATIVE_RENDER | Engine functions | Recording policy |
|---|---|---|
| Unset | Same as workers-callbacks when supported | Existing compatibility checks still apply. |
| 0, off, empty or unknown | Original | Jaxe defaults and existing list overrides |
| 1 | Replace 16 entry points | Immediate D3D12 recording for the entire process, including fallbacks. Disables recorded lists and their parallelism. |
| workers | Same 16 replacements | Retain Jaxe's existing ordered stream, compact indexed setting and replay workers. Requires recorded lists to be enabled. |
| workers-callbacks | Same 16 replacements | Preserve worker recording and invoke eligible state callbacks synchronously on the title thread. Requires recorded lists. |

Compare `workers` with `workers-callbacks` on the same binary to isolate callback handling. Both retain command replay. Use `0` for the original baseline. The new default is experimental and its performance varies by workload.

Polaris and other legacy barrier paths keep original recording. The same applies with `JAXE_NOTED_LISTS=0` or when automatic list selection skips workers on systems with fewer than eight available logical processors. No additional mesh experiments are enabled by this default.

## GPU profiles

HV-07 uses one recording path across eligible GPUs. On RX 5000 it feeds the existing mesh emulation path. The three mesh experiments below each require an explicit switch. RX 6000 and RX 7000 use their existing pipeline, shader and resource handling, including the RX 6000 shadow and glass fixes. The RX 7000 memory budget does not select a different recorder. Eligibility alone does not establish performance or visual parity on a particular card.

## Coverage

- On the Series 1.0.2.1 build, Jaxe checks the executable identity, image bounds and all 16 entry points before installation. An unsupported build, mismatched entry, legacy barrier path or incompatible list mode keeps normal behavior. An unexpected installation failure stops startup before any partially installed set can run.
- Direct and indirect vertex, indexed, mesh and compute work, including async compute, use typed arguments. The engine's binding and barrier helpers apply pending state. Jaxe issues work through its existing D3D12 draw state. This skips the usual engine function body. Stock Jaxe already keeps list packet limits at zero to force calls through its method table.
- Unsupported contexts, unsupported callbacks and converted primitives keep their original functions. A direct mesh dispatch follows the list selected after the barrier flush. Async indirect buffer work flushes before reading dirty state. Native indirect commands check the signature and buffer types and require a complete argument record in the supplied resource. Unrecognized layouts go through the ordinary list validator.
- Copies, clears, queries, ray tracing, resource creation, shader handling and presentation keep their existing implementations. This covers one part of the renderer. It does not remove all runtime translation.

## Callback handling

The original direct and worker modes defer calls requiring callbacks to the engine. With `workers-callbacks`, Jaxe checks the registered entry against the supported image's executable section and requires a non-null, aligned counter. It leaves nested callbacks and unsupported registrations with the engine before consuming state. The recorder still relies on the title to supply live objects of the correct type.

The title thread runs the callback with the original context, dirty mask and user data. The shared counter brackets the call. Graphics and compute merge pending state before the callback and reload the affected mask afterwards. The original mask controls propagation across queues. Graphics chooses its binder before merging any new pending bits. Async indirect buffer work validates first, flushes barriers once and samples the mask afterwards. No callback or borrow of title state is deferred to a worker.

## RX 5000 experiments

These switches are independent of native interception. Set a switch to `1` before launch to try it. Unset it and restart to restore the usual path. All three rendering switches require fast mesh emulation on an RX 5000 profile with enhanced barriers.

| Switch | Behavior | What to check |
|---|---|---|
| `JAXE_RDNA1_WIDE_MESH` | On the 256 MiB output tier, try 384 MiB only at pressure level zero with at least 1 GiB available below the memory target. Keep the 64 MiB index budget, the original shader selection and the original slice limits for counted or multi-record calls. Retry the stock sizes on allocation failure. | Look for 402653184 output bytes in `mesh scratch ready`. Allocation is persistent. Follow pressure, hitches and residency through the entire route. |
| `JAXE_RDNA1_MESH_COMMANDS` | Keep the index view on uninterrupted slices of an indexed draw. Skip argument transitions on direct work with no map. Schedule the independent output transition alongside the first indirect transition. | Check `compact_commands`, indexed and empty slots, pixel output, binding resets and device errors. Indirect work keeps all required transitions. |
| `JAXE_RDNA1_BATCH` | In recorded lists with `JAXE_RDNA1_PAIRS` in execute mode, allow up to eight graphics binding updates between two single mesh records in one chunk. The second draw receives its updates after the first. Diagnostics builds keep ordinary recording. | Compare `binding_candidates` with `binding_pairs` and check partial draws, retries and total draw counts. A candidate can still fail the read-only pipeline and resource checks. |
| `JAXE_RDNA1_TIMES` | Diagnostic only. Enable preparation, mesh compute, index conversion and unpack times with up to 16,383 marks. The default card capture samples one frame in sixteen. `JAXE_CARD_TIMES=0` disables the capture. | Check `RX 5000 mesh GPU totals across marked lists`, interval counts and `dropped_marks`. Keep timing diagnostics separate from throughput comparisons. |

Native workers also cache the selected list methods and store ordinary uncounted indirect calls in five words while retaining the original eight-word handoff accounting. Existing paired mesh records use their own packing. A clean pending mask skips redundant writes and still runs any requested callback. Compare the previous and current worker builds with the same mode to isolate these changes.

## Verification

Look for `native renderer active` with `entries=16`, `mode=WorkerCallbacks` and `default=true` on a supported launch without an override. Compare successive `native render totals` during gameplay. With `JAXE_NATIVE_RENDER=0`, neither the activation line nor native totals should appear.

| Counter | Meaning |
|---|---|
| vertices, indexed, mesh, groups | Direct calls routed to Jaxe draw state, before final pipeline readiness and any render guards |
| indirect | Native indirect operations accepted by the backend, including predicated work |
| queued | Worker mode calls written to the stream. Delivery requires a later drain. |
| original | Engine fallbacks before a state change. Sum of invalid_input, no_list, unsupported_list, topology and callback. |
| callback | Fallback because the call could require an engine callback. The async buffer entry checks registration before its barrier flush. |
| callbacks_run, callback_sites | Completed callbacks in the new mode, in the order of the 16 entries in `apps/jaxe/src/native_render.rs`. These overlap handled operations. Exclude them from the interception total. |
| other_layout | Direct indirect commands passed to the existing list validator |
| masked | Graphics work suppressed by the engine's missing-program condition |
| skipped | Rejected native indirect commands. Includes bad_range and bad_object. |
| asynchronous | Async compute subset. Overlaps work and rejection counts. |

Check dropped draws, frames and motion separately. Keep cache state, effective frame interval and camera fixed across builds. Compare stock to workers to examine the engine replacements with the usual stream. Compare workers to 1 to examine the cost of switching to immediate recording. A single flyby cannot establish a repeatable gain.

Run device tests in separate processes because each selects a process-wide mode. Use a disposable shell for the environment variables.

```powershell
cargo test -p jaxe --features bench --bin jaxe native_render::
cargo test -p jaxe-gpu --features bench --lib list::native::tests::
$env:JAXE_NOTED_LISTS = '1'
cargo test -p jaxe-gpu --features bench --lib -- --exact --ignored list::native::device_tests::native_target_uses_live_list_and_rejects_foreign_tables
cargo test -p jaxe-gpu --features bench --lib -- --exact --ignored list::noted::tests::native_workers_record_after_bindings_and_drain_on_submission
cargo test -p jaxe-gpu --features bench --lib -- --exact --ignored list::noted::tests::native_callback_workers_preserve_binding_order_and_drain_on_submission
cargo test -p jaxe-gpu --features bench --lib -- --exact --ignored list::noted::tests::indexed_method_reaches_recording_hook_and_drains_real_list
```
