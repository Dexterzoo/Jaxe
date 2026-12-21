# Screen probe shader optimization

**System → Shaders → Shader optimizer** defaults to **Auto** on every GPU. New installs and upgrades need no configuration. The launcher retains saved choices. Older setups without a choice use Auto. Confirming **Detect now** also resets this setting to Auto. Changes apply on the next launch or shader preparation.

The launcher selects the original optimizer on RX 6000 and the LARP-AMD optimizer on RX 7000 and RX 9000. Other GPUs keep their existing settings. The RX 7000 native half multiply-add choice stays with the launcher. Neither additional pass changes the legacy multiply setting. In particular, do not enable plain multiplication to speed up this shader. It can turn a zero contribution into a NaN.

On the current engine, **Auto** runs **PLACE followed by Split Joins** on every GPU for one shader, `CS_ScreenProbes_ActivateRays` (`39f0e9aeb156a61c`). [The selector](../crates/jaxe-shader/src/emit/probe.rs) uses the same passes as **Combined**. No benchmark or extra trial compile runs at startup.

This default is experimental. Reports on [RX 6600](https://github.com/skuza-oss/vodka/pull/3586) and [RX 6800](https://github.com/skuza-oss/vodka/pull/3964) motivated the original RX 6000 trial. Earlier RX 9070 XT trials did not establish a repeatable frame-rate gain. The combined default still needs gameplay, stability and visual checks across GPU families.

- [PLACE by saka in VIcity](https://github.com/saka-at/vicity/commit/c82eefd77e30c519a9ebb7225db313275085bd66) finds matching calculations on the branches entering a join. It shares pure arithmetic before the branches, then moves results closer to their uses. Guarded integer operations, memory accesses, barriers and operations that read other lanes stay in place. The selected optimizer handles cleanup.
- [Split Joins by DexterZoo](https://github.com/JaxeMaster/Jaxe/pull/193) runs afterwards. It can duplicate blocks to reduce register pressure. It keeps Jaxe's existing loop folding and hoisting rules, including the loop limit for invalid cascade positions. Larger shader binaries can still use fewer registers.
- [Raikzer's VODKA change](https://github.com/skuza-oss/vodka/pull/3964) inspired the restriction by shader hash in both translation and caching. The program rule records the effective pair of passes. Switching trials preserves the cache keys of unrelated programs. The global source key stays compatible with v2026.12.20.1. Only probe variants using additional passes include the probe-specific sources in their key.

## Launcher choices

**Original** keeps the normal optimizer for your GPU and skips the two experimental passes. Remove `JAXE_PROBE_OPT` and `JAXE_SPLIT_JOINS` from **System → Diagnostics → Advanced switches** to let the selector control both passes. The separate RX 6000 rollback engine has no probe optimization support.

| Launcher | `JAXE_PROBE_OPT` | Probe passes |
| --- | --- | --- |
| Auto | `auto` or unset | PLACE followed by Split Joins on every GPU |
| Original | `base` or `0` | Baseline and rollback |
| Split Joins | `split` | Split Joins |
| PLACE | `place` | PLACE |
| Combined | `both` | PLACE followed by Split Joins |

An explicit `JAXE_SPLIT_JOINS` still decides splitting, including its off, expanded and global modes. PLACE requires reuse and dead code elimination. Existing manual optimizer masks remain authoritative. No VIcity mask bits are imported.

## Developer checks

For comparisons, restart between runs and clear manual overrides for `JAXE_PROBE_OPT`, `JAXE_SPLIT_JOINS`, `JAXE_LOOP_FOLD` and `JAXE_HOIST_LOOPS`. Leave the launcher's hardware settings intact.

Run the unit tests with `cargo test --locked -p jaxe-shader -p jaxe-gpu --lib`. For the Windows driver test, set `JAXE_TEST_CONTAINERS` to a private folder with the original probe and light gather (`9c15f00bc28065f6`) as `*.compute.cdxil` files. Run `cargo test --locked -p jaxe-shader --features host --test probe -- --ignored --nocapture`. The test checks bindings, per-program cache keys, DXIL validation and pipeline creation. Simulated launcher settings exercise both translators. Only the installed adapter is tested for driver acceptance.

Before release, compare Auto against Original on each GPU family. Test all four modes on the same build, measure the target dispatch and verify control shaders. Follow the [performance protocol](../.agents/skills/jaxe-performance/references/protocol.md) for clean paired laps, tails, memory, stability, cold preparation, warm restarts and separate lighting and motion review. Recheck Auto against the winning mode, then verify rollback. Keep the baseline if evidence is missing or results disagree.
