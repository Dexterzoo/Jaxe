# Streaming and submission experiments

Try one change at a time. Unset the switches to return to the usual paths.

- **BC7** — `JAXE_BC7_DISK=1` loads up to 64 one-MiB row entries in a background worker under the local cache in `bc7-rows-v1`. Existing row eligibility still applies. Bad checksums, busy slots and early misses fall back to ordinary detiling. Keep the cache private. Delete only that folder with Jaxe closed to reset it.
- **Priority** — `JAXE_SUBMITTED_FIRST=1` restricts new translation jobs to outstanding submitted lists until the final waiter leaves. Running jobs finish.
- **Worker count** — F10 → Quick cycles translation workers from Default through 32 for the next start. Reset Quick to clear it. A numeric `JAXE_NOTED_THREADS` takes precedence. Recording workers remain separate.
- **Submission** — `JAXE_ORDERED_SEND=1` sends closed lists and their signals from one worker for submissions sent ahead. The caller waits for CPU acknowledgement before publishing fence values. This deliberately limits overlap.
- **Copy budget** — `JAXE_COPY_SHARED_BUDGET=1` charges buffer upload bytes and planned buffer readback spans to the existing texture copy allowance. Mandatory traffic still runs, even above budget.
- **Texture requests** — Use the bundled shaders on a supported AMD device. Set `JAXE_RADEON_LIGHTING`, `JAXE_FINAL_GATHER_0`, `JAXE_FINAL_GATHER_1`, `JAXE_GI_HISTORY`, `JAXE_LIGHTING_PROBES`, `JAXE_PROBE_CHAIN`, `JAXE_PROBE_WRITERS` and `JAXE_LIGHTING_STATS` to 1. Set `JAXE_FAST_COMPUTE_SHADERS=0` for this test. The Fast Compute pack can override these three shaders and suppress their counters. Leave the separate irradiance guard off. Keep the matching diagnostic subfolders with the pack.
- Search the log for `shader texture requests`. Only a paired before/after GPU readback from a matching variant produces a row. The two gathers report atlas requests by LOD, sky requests by floored LOD clamped to 0–7, both height fields and selected depth, normal and material reads. Temporal history reports 20 inputs. Counts are per participating lane and texture instruction, including each gather channel separately. These are shader requests. They do not measure physical fetches, cache misses, unseen resources or residency, and never drive eviction.

Check queue stalls, frame times, memory, copy completion and picture quality before adopting any setting.
