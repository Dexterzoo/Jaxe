# Radeon pedestrian skinning

Jaxe automatically selects the workaround on identified RDNA 3 and 3.5 adapters, including RX 7000. It targets compute program `dd24ff46af3ae6ee` on native Windows Radeon with the new optimizer and its facts pass. RX 6000 and the legacy optimizer keep their current behavior. A missing byte-offset view feature alone does not identify an RX 6000. Set `JAXE_PED_SKINNING_FIX=0` to disable it or `1` to test it on another eligible Radeon such as RX 9000. Restart after changing the setting. The existing `JAXE_REPEATED_TESTS=0` override also disables the fold. Only this program needs a separate cache entry.

The optimizer can remove a repeated count test when all paths that supply a record prove the first search ran. It preserves the skip edge and the original join. Adapted from [Vodka v0.9.0](https://github.com/skuza-oss/vodka/blob/v0.9.0/crates/larp-shader/src/emit/bitcode/opt/amd_branches.rs) by LeagueRaINi, VGLALALA and hodenbaer.

For the offline check use a D3D12 device, DXC, a DXIL validator and a private `created-shaders.bin` containing the target and `3e28ebd6128bd351`. Point `JAXE_TEST_SHADER_CACHE` at that file.

```powershell
cargo test --locked -p jaxe-shader --lib ped_search
cargo test --locked -p jaxe-shader --features host --test ped_skinning -- --ignored
```

On an RX 7000 compare moving pedestrians and animals, their shadows and reflections with the switch off and on. Check the same scene on an unaffected card.
