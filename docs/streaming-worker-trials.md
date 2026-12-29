# Streaming and submission experiments

Try one change at a time. Unset the switches to return to the usual paths.

- **BC7** — `JAXE_BC7_DISK=1` loads up to 64 one-MiB row entries in a background worker under the local cache in `bc7-rows-v1`. Existing row eligibility still applies. Bad checksums, busy slots and early misses fall back to ordinary detiling. Keep the cache private. Delete only that folder with Jaxe closed to reset it.
- **Priority** — `JAXE_SUBMITTED_FIRST=1` restricts new translation jobs to outstanding submitted lists until the final waiter leaves. Running jobs finish.
- **Worker count** — F10 → Quick cycles translation workers from Default through 32 for the next start. Reset Quick to clear it. A numeric `JAXE_NOTED_THREADS` takes precedence. Recording workers remain separate.
- **Submission** — `JAXE_ORDERED_SEND=1` sends closed lists and their signals from one worker for submissions sent ahead. The caller waits for CPU acknowledgement before publishing fence values. This deliberately limits overlap.
- **Copy budget** — `JAXE_COPY_SHARED_BUDGET=1` charges buffer upload bytes and planned buffer readback spans to the existing texture copy allowance. Mandatory traffic still runs, even above budget.
- **Probe atlas** — On supported AMD devices use the matching counter shaders and enable `JAXE_LIGHTING_PROBES`, `JAXE_PROBE_CHAIN`, `JAXE_PROBE_WRITERS` and `JAXE_LIGHTING_STATS` with value 1. Check the probe report for `atlas_lod0` through `atlas_lod3` on the translucent gather. Values count explicit shader requests. They cannot establish cache misses, residency or general texture demand.

Check queue stalls, frame times, memory, copy completion and picture quality before adopting any setting.
