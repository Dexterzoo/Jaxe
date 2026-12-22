# Tinted vehicle glass

On native Windows, Radeon uses immediate discard by default in pixel program `c5d4ff74b695d1f2`. RX 6000 keeps its existing policy. Leave `JAXE_KILLS_GO_ON` and `JAXE_NO_LIVE_QUADS` unset for the test. An explicit selection takes precedence. Set `JAXE_TINTED_GLASS_FIX=0` and restart to opt out. Unset it for automatic selection. Only this program needs a separate shader cache entry.

Adapted from LiquidChrist's [Vodka #1928](https://github.com/skuza-oss/vodka/pull/1928). Check a tinted car from inside and outside, then check a clear window and the existing fire and foliage effects in motion.

For the offline check use a D3D12 device, DXC, a DXIL validator and a private `created-shaders.bin` containing the target and `59b1ba494f18c894`. Point `JAXE_TEST_SHADER_CACHE` at that file.

```powershell
cargo test --locked -p jaxe-shader --features host --test tinted_glass -- --ignored
```
