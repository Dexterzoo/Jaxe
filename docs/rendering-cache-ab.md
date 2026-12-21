# Rendering and cache batch test results

This is one untrimmed A/B observation on 21 December 2026. A was [#466](https://github.com/JaxeMaster/Jaxe/pull/466) at `37b9d6191e7bf7cea313ca8e8109b2bf5f252110`. B was the local default-on candidate based on that revision. See the [runtime switches and inspection tools](shader-cache-and-frame-analysis.md).

The published branch integrates the changes on `d04b252` after #465 and #466 landed. The drive predates that integration, the mapped cache repair, the compatibility check for a test-only source change, and the extra stalled-presentation dump hook. Its timing applies to the two binaries identified below. Final integration checks are separate.

## Drive

Ryzen 9 9900X, Radeon RX 9070 XT, 2560 × 1440 output, uncapped, 24 pipeline workers, hardware compute enabled in both arms. Both used the same Play save copied after normal game exit, matching settings, and isolated copies of a populated cache. The starting save hashes matched. The starting cache lists matched in paths and file sizes across 783,445 files. Each arm ran once at 20 m/s on the same 4,698.6 m route with zero seconds of settling and no warmup. No laps were discarded.

| Measurement | A | B |
| --- | ---: | ---: |
| Shader hold, approx. seconds | 64 | 60 |
| Launch to first scene, seconds | 93.029 | 90.866 |
| Lap duration, seconds | 234.934 | 234.936 |
| Frames on the route | 11,485 | 11,677 |
| Average route FPS | 48.89 | 49.70 |
| New 100 ms / 500 ms hitches during the drive | 0 / 0 | 0 / 0 |
| Median of complete windows' p95, ms | 24.1 | 24.0 |
| Median of complete windows' p99, ms | 27.0 | 27.0 |
| Longest frame in complete windows, ms | 57.9 | 49.1 |
| Mean reported CPU preparation per frame, ms | 2.069 | 2.058 |
| Mean reported GPU wait per frame, ms | 0.247 | 0.322 |
| Mean reported dropped work per frame | 37.38 | 42.44 |
| Sampled peak private memory, MiB | 10,706 | 10,773 |
| Minimum sampled VRAM headroom, MiB | 3,511 | 3,431 |
| Storage waits over 100 ms | 3 | 3 |
| Longest reported storage wait, ms | 131 | 130 |

Average route FPS rose 1.67% and first scene arrived 2.16 s sooner. GPU wait rose 0.075 ms, reported dropped work rose by about five per frame, private memory rose 67 MiB and VRAM headroom fell 80 MiB. The AMD lamp-lens prepass exclusion appears among the top skips in both arms. The cause of the difference remains open.

The release builds omitted the optional `bench` feature, so the requested perf CSV was unavailable. Route FPS uses the drive's frame count and exact lap timestamps, including the first five seconds. Hitch counts use changes in the cumulative engine counters bracketing the route. Frame-time summaries use 45 complete reporting windows per arm. Full-lap p95, p99 and p99.9 and peak VRAM use are unavailable. CPU, GPU and drop values average the periodic reports. Storage waits can overlap other work.

Both sessions finished with no logged lap errors, warnings, freezes or respawns. Both exited cleanly. Two post-lap views per build showed the player, road and shadows. Camera angle and character state differed. The stills cannot verify motion, transparency, traversal stability or visual parity across the route. One pair does not establish a repeatable gain or meet the project's merge criteria.

## Activity and correctness

- B recorded 1,741,087 narrowed barriers and 902 persistent table reuses over the session. Counters include startup and teardown. No page refresh deferrals or ahead-of-demand upload bytes were observed. Those paths need a scene with pending shadow copies and concurrent first-use uploads.
- The first launch built a snapshot. A separate 256-recipe precompile fixture checked 97 migrated hits and then 97 mapped hits with the loose entries removed from the test cache. Both comparisons had zero mismatches. The initial repacker could lose other packed entries after repairing a single one. The final implementation keeps valid mapped entries and gives repaired loose entries precedence.
- All 25,692 emitted DXIL files were byte-identical across the two drive engines on the local shader corpus. The updated engine loaded an independently installed pack, refused an incomplete pack and rolled back. This test used the same pack contents in both builds.
- All 62 calls to the BC7 row cache had another format. The GPU BC1 decoder rejected 5,280 requests for size or alignment, found the engine busy 286 times and rejected 629 inputs during residual preparation. Its separate D3D12 reconstruction test passed. Hardware compute ran, with 12,131,794 dispatches outside the recognized lighting set. No asynchronous lighting match was observed.
- Two synthetic Direct3D captures replayed offline. The changed draw was correctly reported as draw 2. Pixel history showed black, red and green. The equal-capture control reported no difference. Full Jaxe capture replay remains unverified.
- A real Windows minidump passed header and rotation checks. Actual crash and hang recovery remains untested.

## Integrated branch checks

Release binaries for the offline checks had SHA-256 hashes `930A7EA3843E21B3A83678AB63279EAF63AF32BEF7793CB2E6D30A8D07015A92` (main at `d04b252`) and `FB189C801172FE7305B658046A53E754BDA5AD182CC660D4D832EBCEA04E2C6C` (candidate). Neither was used to time the drive.

- Precompile the same 256 recipes in isolated caches first with #466 and then, separately, with main. The first integration missed all 97 #466 translations due to a test-only edit to the source fingerprint. After the fix the integrated candidate audited 97 hits for each cache, then 97 hits again using only each packed snapshot. There were zero mismatches.
- Corrupt one digest byte in each private mapped-only fixture. The earlier repacker left one entry. The fixed build audited the 96 intact hits, repaired one and audited 97 on the next run. Both repaired snapshots matched all 97 original key and value pairs exactly. Disabling migration and mapping yielded zero hits on the first attempt and 97 loose hits on the next. The empty audit correctly failed.
- The independent replacement pack was selected at precompile. An incomplete pack failed with the active selection unchanged. Rollback selected the bundled files.
- `cargo test --locked --workspace -- --test-threads=3` passed 1,320 tests with 82 ignored. The ignored D3D12 BC1 reconstruction test passed separately. The bench feature check, 42 agent helper tests and 3 regression tool tests passed. Resuming the tool step kept its attempt count at one. Two fence tests had timed out during an earlier loaded run and passed in the integrated suite. The first integrated build attempt collided on shared generated shader files. Building the shader outputs separately succeeded.

- The offline corpus comparison on current main and the integrated candidate produced 25,692 byte-identical DXIL files with no missing or extra outputs. Programs that emitted no file in either build are outside the comparison.

## Drive build identities

| Arm | SHA-256 |
| --- | --- |
| A | `97D1D6CF02DFEA847F3A4785BE9D568C463F5C5432FA9B8E5519EE6EB239C872` |
| B | `573F9787C1618B2E090E1F0D6B36B540B5875C4D39AFE7D664ED19B423469DC6` |

For rollback, use the per-feature overrides or the #466 executable and its matching package. Keep the private logs, captures, shader files and saves local.
