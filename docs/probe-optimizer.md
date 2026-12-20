# Screen probe shader optimization

Players can leave the launcher's Auto setting alone. It selects the original optimizer on RX 6000 and the LARP-AMD optimizer on RX 7000 and RX 9000. The RX 7000 native half multiply-add choice stays with the launcher. Neither additional pass changes the legacy multiply setting. In particular, do not enable plain multiplication to speed up this shader. It can turn a zero contribution into a NaN.

The only candidate is `CS_ScreenProbes_ActivateRays` (`39f0e9aeb156a61c`). Automatic selection in [probe.rs](../crates/jaxe-shader/src/emit/probe.rs) requires an exact match on the selected DXGI adapter name and the effective optimizer mask after host capability checks. Unqualified combinations keep their existing translation. No measurements or trial compiles run at startup. The profile list is currently empty. The RX 9070 XT trials did not establish a repeatable frame-rate gain.

- [PLACE by saka in VIcity](https://github.com/saka-at/vicity/commit/c82eefd77e30c519a9ebb7225db313275085bd66) finds matching calculations on the branches entering a join. It shares pure arithmetic before the branches, then moves results closer to their uses. Guarded integer operations, memory accesses, barriers and operations that read other lanes stay in place. The selected optimizer handles cleanup.
- [Split Joins by DexterZoo](https://github.com/JaxeMaster/Jaxe/pull/193) runs afterwards. It can duplicate blocks to reduce register pressure. It keeps Jaxe's existing loop folding and hoisting rules, including the loop limit for invalid cascade positions. Larger shader binaries can still use fewer registers.
- [Raikzer's VODKA change](https://github.com/skuza-oss/vodka/pull/3964) inspired the restriction by shader hash in both translation and caching. The program rule records the effective pair of passes. Switching trials preserves the cache keys of unrelated programs. The global source key stays compatible with v2026.12.20.1. Only opted-in probe variants include the probe-specific sources in their key.

## Developer checks

For a trial, set `JAXE_PROBE_OPT` in the engine environment and restart between runs. Leave the launcher's hardware settings intact and clear manual overrides for `JAXE_SPLIT_JOINS`, `JAXE_LOOP_FOLD` and `JAXE_HOIST_LOOPS` for the comparison.

| Value | Probe passes |
| --- | --- |
| unset or `auto` | Qualified profile, otherwise baseline |
| `base` or `0` | Baseline and rollback |
| `split` | Split Joins |
| `place` | PLACE |
| `both` | PLACE followed by Split Joins |

An explicit `JAXE_SPLIT_JOINS` still decides splitting, including its off, expanded and global modes. PLACE requires reuse and dead code elimination. Existing manual optimizer masks remain authoritative. No VIcity mask bits are imported.

Run the unit tests with `cargo test --locked -p jaxe-shader -p jaxe-gpu --lib`. For the Windows driver test, set `JAXE_TEST_CONTAINERS` to a private folder with the original probe and light gather (`9c15f00bc28065f6`) as `*.compute.cdxil` files. Run `cargo test --locked -p jaxe-shader --features host --test probe -- --ignored --nocapture`. The test checks bindings, per-program cache keys, DXIL validation and pipeline creation. Simulated launcher settings exercise both translators. Only the installed adapter is tested for driver acceptance.

Before adding a profile, compare all four trials on the same release build, check the target dispatch and verify control shaders. Follow the [performance protocol](../.agents/skills/jaxe-performance/references/protocol.md) for clean paired laps, tails, memory, stability, cold preparation, warm restarts and separate lighting and motion review. Recheck Auto against the winning mode, then verify rollback. Keep the baseline if evidence is missing or results disagree.
