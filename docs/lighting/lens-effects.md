# Lens effects and lighting diagnostics

## Enable the effects

Open **Detail > Lighting & effects > Lens effects** in the launcher. Choose a look and start the game. If you already have the game open, restart it to apply the choice.

| Choice | Result |
| --- | --- |
| Native | Default. Use the original halos, starbursts, ghosts and bloom. |
| Soft | Use 65% light halo strength, 65% strength per starburst pass, 50% lens ghost strength and softer bloom. |
| Custom | Show separate controls for starbursts, lens ghosts, bloom and the two experimental precision and exposure options. The launcher remembers these values when switching presets. |

Use **F10 > Picture > Lens flare intensity** to fine-tune the master level during play. It stays independent of the selected look. For the original flare intensity, choose **Native** and set the intensity to **100%**. If the launcher says the RX 6000 engine lacks support, select **Graphics > Memory and stability > Engine > Newest** before selecting a look. The fog guard and invalid pre-exposure correction are automatic.

## Player behavior

* **Lens flare intensity** defaults to **100%** in the launcher and F10 Picture on title build 1.0.2.1. It scales both the frame's flare intensity and the light halos drawn separately by `PS_corona`. At 0% lamps, beams and reflections stay visible. At 100% the selected look is preserved. Cancel restores the prior setting.
* To compare, park facing a bright streetlamp at night and switch between 100%, 0% and 50% in F10. Watch the halo against the dark background. **Soft** and **Custom > Bloom > Soft** apply a 65% halo multiplier before the slider, so a 50% slider gives 32.5% of the original additive halo. These percentages describe the effect before tone mapping.
* A development launcher Profile that wrote 50% migrates to 100%. If an old settings file and the launcher's previous write both say 50% with no recorded manual pick, that case is indistinguishable from the old default. Explicit launcher picks, F10 changes and unowned settings are preserved.
* RX 6000 **Auto** with package 3 uses the current executable and retains the RX 6000 shaders. The lens controls work there and on **Newest**. The legacy **RX 6000 build** lacks the controls. The runtime still checks the title version and hook installation.
* The fog correction checks the native code length and FNV key of the tile classifier before modifying its four instruction ranges. It drops padding coordinates before list reservation. The implementation and decoder tests adapt [LARP aa41b84c](https://git.larpcity.xyz/larpcity/larp/src/commit/aa41b84cf318b7228f52b4afb987dc0d8dfa71b8/crates/larp-shader/tests/fog_tile_bounds.rs) under GPL-3.0-or-later.
* FSR and DLSS keep finite positive pre-exposure. Zero, negative, infinite and NaN inputs use 1.0. Occurrences are counted by category and logged at powers of two.
* The Native lens preset keeps the game’s original glare, ghosts and bloom. The AMD lamp workaround and rendering fixes apply independently.

## Flicker on approaching vehicles with FSR 4

To try the experimental fix, keep **Graphics > Upscaling > Upscaler** on **FSR** and **FSR version** on **4.1 (FSR 4)**. Add `JAXE_FSR_HIGHLIGHTS=1` under **System > Advanced switches**, then restart. Look for `FSR 4 HDR highlight compression recorded` in the engine log. Remove the switch and restart to undo it. Sharpening and flare intensity keep their selected values.

On the RX 9070 XT, the player saw approaching headlights flicker with FSR 4.1.2 and stay steady with 3.1.6. A nighttime test with highlight compression made 4.1.2 look steady to that player. The test used Series X, 2560 × 1440, default render scale, sharpening at 1.0, flare intensity at 100% and frame generation off. Traffic varied between runs. Neither version bound a reactive or transparency mask.

The switch adds one compute pass on the linear HDR output of FSR 4 before the game's tone mapping. It reduces extreme brightness peaks across the image, including other light sources and reflections. This can change bloom and the brightness of traffic signals. It needs a single-mip RGB9E5 output and GPU support for typed reads and writes. It stays off by default. It leaves FSR 2, FSR 3, other upscalers and SDR input alone. The linear HDR input flag is independent of the display's HDR setting.

For the previously tested fallback, select **FSR version > 3.1 (FSR 3)** and restart. **Auto** requests 4.1. The installed runtime determines the exact version.

Keep the lens preset and flare intensity fixed. With frame generation off, park facing traffic at night. Watch each lamp, its halo and the beam on the road separately. Compare the same camera and resolution with FSR on and off. Check a stationary lamp and a daytime drive as controls.

FSR uses reactive and transparency masks to decide how much of a previous frame to keep. When a mask uses a separate texture for a different format, Jaxe refreshes the copy before changing the source texture’s state. If the copy fails, FSR runs without that mask for the frame. A failed color, depth or motion input skips the dispatch. The next valid frame starts fresh history for both FSR and frame generation. These checks are automatic and leave the lens controls alone.

With `JAXE_OPTICS_TRACE` enabled, find `optics FSR` in the engine log. The six `aliases` entries cover color, depth, motion, exposure, reactive and transparency in that order. `Copied` means a separate view was prepared. `Failed` marks an unusable input, including a conflict with the output. Check `reactive` and `transparency` for actual presence. A slot can read `Direct` when the game supplied no texture. If both masks are present and direct throughout a flicker, investigate another cause.

The copy order and failure handling draw on [VGLALALA’s VODKA change](https://github.com/skuza-oss/vodka/pull/3606) and [LarpCity’s FSR work](https://git.larpcity.xyz/larpcity/larp/commit/3e602471c3dae6c6d4d3a67ad089ed9ca4280a49).

## ZonX 1.3.3 changes

The **Newest** engine includes the [ZonX 1.3.3 rendering and frame pacing changes](https://github.com/zounio/ZonX/commit/539c2dcd5d8b674de360ce15c577672fd29dea51). The separately distributed RX 6000 engines are unchanged.

On AMD, Jaxe skips the car lens alpha prepass (`3f1c61d954b46f31`) to address sparkling pixels on headlights and taillights. The game still draws the lenses and the light beams. The workaround applies to all three lens presets. To compare it, enter `JAXE_AMD_SKIP_LENS_PREPASS=0` in Advanced switches and restart. Keep the same car and camera position. Compare the lamps at noon and at night, then check the beam on a nearby wall.

On game build 1.0.2.1, **Detail > Reflections > Ultra** selects full-size car paint, High global illumination and the matching reflection shaders at startup. Glass and water each have a separate full-size option. Restart after changing these settings. Leaving Ultra restores the saved GI preference. Full-size reflections can increase GPU load. Other Radeon lighting options remain independent.

The launcher enables ordered queue submission on a worker, dependency-checked groups and asynchronous paging of committed read-only textures. It retains the normal creation path if a driver rejects paging. Only compatible graphics buffer uploads with explicit transitions can join the game lists. Mixed uploads and card checks retain their fence boundary. The worker drains before presentation, queue release and blocking fence waits. GPU timing disables it.

To compare frame pacing, use the same route at the same resolution after shader warmup, with frame generation off. Check frame times and slow frames alongside missing textures, shadow flicker, geometry and fire effects. The first run may rebuild cached translations. No performance gain has been measured for this Jaxe build.

| Advanced switch | Effect after restarting |
| --- | --- |
| `JAXE_AMD_SKIP_LENS_PREPASS=0` | Draw the original AMD lamp prepass. |
| `JAXE_SUBMIT_AHEAD=0` | Submit on the calling thread, including Jaxe’s usual submission merging policy. |
| `JAXE_SEND_AS_PREPARED=0` | Keep each submission together ahead of memory waits. |
| `JAXE_FOLD_SENDS=0` | Keep the upload signal boundary. The alias `JAXE_COALESCE_SENDS=0` also disables folding. |
| `JAXE_ASYNC_RESIDENT=0` | Create read-only textures resident. |
| `JAXE_CULL_FIRST=0` | Restore the previous pipeline wait policy for depth and culling. |
| `JAXE_GI_REFLECT_FIX=0` | Outside full-size mode, disable both temporal reflection rules and their extra group memory. An explicit `JAXE_REFLECTION_RULES=0` also disables them unless the new switch overrides it. |
| `JAXE_AMD_PLAIN_BRANCHES=0` | Disable branch normalization on AMD. |

The shader translator also separates AMD texture size queries with four character head exceptions, keeps 32-lane ballots and computed lane reads within their half of a 64-lane AMD wave, and raises the default iteration budget only for loops containing whole-wave sections. This targets missing fire pixels and long triangles from burning trees.

### Source and tests

The port adapts GPL-3.0-or-later code by zounio and the contributors listed in the [ZonX 1.3.3 notices](https://github.com/zounio/ZonX/blob/v1.3.3/THIRD-PARTY-NOTICES.txt). Credit goes to clancy-larp and its upstream contributors for AMD, wave, depth and fire fixes, DILIH and GimzzyLarp for culling detection, Gatewayzero and LarpCity #5706 via iceboerg00/larp-amd for the worker, iPixzl/larp a0267cf for residency and sousanamain/larp d89cfd7 for upload batching. Jaxe already carried joeytho’s full-size reflection option and the corresponding temporal program edits from VODKA and its contributors.

For an isolated hardware check, run `cargo test --locked -p jaxe-gpu --lib folded_upload_and_async_texture_on_device -- --ignored --nocapture` on a D3D12 device that supports asynchronous residency. This enqueues a committed texture and checks bytes copied across two lists submitted together. It does not evaluate the appearance of an in-game scene.

## Fog comparisons

**F10 → Picture → Detail → Fog resolution** uses the selected GPU at startup.
The automatic choice is 100% for desktop RX 7700, 7800, 7900 and 9070 models
and desktop GeForce RTX 3080, 3090, 4070–4090 and 5070–5090 models with
at least 10 GiB of dedicated memory (rounded). Other adapters, including RX
6000 and earlier, Intel, laptop and unrecognized models, start at 75%.
These are starting points. Choose any of the four sizes on any GPU.

Drag the slider or select it and use Left and Right.
Confirm the choice and restart the game. With an upscaler, 100% follows its input
resolution. A lower setting can reduce GPU work and memory use.

| Slider | Saved value | Fog grid |
|---|---|---|
| 37.5% | `off` | Original reduced grid |
| 50% | `on` | Half the render width and height |
| 75% | `75%` | Three quarters on each axis with smoothing |
| 100% | `100%` | Full render size with smoothing |

Existing `volumetrics_raymarch_resolution_unclamped` choices under `[untested]`
still work. New files list the key under `[picture]`. A missing key or
`default` selects the automatic size. Explicit values survive a GPU change.

At the same render size, 75% has about 2.25 times as many cells as 50% and 100% has
four times as many. Both add two depth-aware passes on compatible fog buffers.
They can cost GPU time and memory. The smoother skips unknown shaders, replacements,
unsupported texture layouts and incomplete reconstruction pairs. On RX 9000 it also
limits isolated blue spikes. An unsupported executable keeps the original 50% grid.
For a grid-only comparison set `JAXE_FOG_FILTER=0` and restart. Check the log for
`fog grid installed` and `fog smoothing recorded` separately. The second message
includes the actual texture dimensions. Compare lit mist against nearby foliage and
check motion and exposure over several sweeps. Particle spray may use another pass.

The grid options were inspired by [Joey and Doc's work in Sauce](https://git.gtahub.st/wearefreess/Sauce/releases/tag/1.5.0).
The depth and display-buffer approach follows [Darner Native and PengVIn](https://git.gtahub.st/TrustNo1/Darner/pulls/1301).
Jaxe uses its own startup calculation, command-list tracking and filter kernels.

The existing tile guard stays on. It rejects the padded row in an 80 × 45 grid before it can consume a slot in either list. This covers the open-sky case in [LARP #5522](https://github.com/leixner/LXlarp/pull/33) without extending every typed buffer view.

Jaxe applies the fog corrections by default to translated shaders. Custom replacements keep their own code and bindings. To compare modes, use **System → Diagnostics → Advanced switches** and restart after changing the value.

| `JAXE_FOG_FIX` | What changes |
|---|---|
| Unset or `1` | Both corrections on AMD. History alone elsewhere. |
| `0` | Original reconstruction and coordinate formats. The separate tile guard stays on. |
| `history` | The two classified passes and the High and Low passes clamp old lighting to one standard deviation around the new samples. They halve the history weight only where the current frame has no sample. |
| `coords` | On AMD, keep the packed tile coordinates as integers in the writer and both readers. Other devices keep their original bindings. |

This adapts [sanleesam's moving-beam work](https://github.com/skuza-oss/vodka/pull/4018) and [whiledos's packed coordinates](https://github.com/skuza-oss/vodka/commit/a0435c2f5880b18d138115a91befd166477cc617) under GPL-3.0-or-later. Only affected translations receive new cache keys. Leave raymarch quality, lighting and full resolution unchanged while comparing.

For outdoor sun shafts, hold the camera still with the sun behind trees, then pan past the same branches. Compare the edges of the beams against roofs and dark foliage. Watch for square patches that persist while stationary and trails that follow the camera.

Use one save with fixed weather and exposure, frame generation off and the same camera path. Compare a moving beam at night, a pole against a foggy lamp, then a slow pan past bright sky. Check stationary fog for additional noise or shimmer and look for missing tiles, trails and light leaking over silhouettes. The effect on [outdoor halos](https://github.com/skuza-oss/vodka/issues/4395) is unverified.

## Developer experiments

For diagnostics only, use the existing Advanced switches field (`Extra` in `jaxe.ini`) for a controlled run. Remove the entry and restart to restore normal behavior. Multiple entries use a semicolon between them. The launcher clears inherited JAXE variables on Play. With direct engine invocations, set the environment variables for that process. Keep the master at 100% when comparing individual passes.

| Entry | Effect |
| --- | --- |
| `JAXE_OPTICS_TRACE=1000..1120` | Log matching CPU draw and dispatch events for frames 1000 through 1119, upscaler settings, fallback occlusion answers and small floating-point readback completions. A diagnostics build also traces judged reads. `1` logs the whole session and can be expensive. |
| `JAXE_FOG_TILE_BOUNDS=0` | Disable the classifier correction for comparison. |
| `JAXE_MASKED_GLARE=0` | Zero RGB in only the eight masked blur programs. |
| `JAXE_UNMASKED_GLARE=0` | Zero RGB in only the eight unmasked programs. |
| `JAXE_STARBURST=65` | Give both families 65% per-pass RGB gain. Individual family values override this common value. |
| `JAXE_LENS_GHOSTS=0` | Zero only the ghost pass. All four gain parameters take integers from 0 to 100, default 100. Alpha and target writes remain present. A chain of passes can compound gains. |
| `JAXE_SOFT_BLOOM=1` | Use 65% light halo strength and the soft final shader. Bloom gain reaches one half at peak 0.28 after local scaling. If the RX 6000 pack lacks this variant, the loader can use the main pack's variant when both native final shaders match byte for byte for the selected vignette. Otherwise bloom stays native and the halo control still works. |
| `JAXE_GLARE_PRECISION=1` | Use a folded sine polynomial at the three unmasked jitter sites. |
| `JAXE_BLOOM_PRECISION=1` | Test a reciprocal residual correction at the pixel bloom weight site, offset 0x14c. |
| `JAXE_EXPOSURE_WAIT=1` | Order compute UAV accesses before the depth-weighted histogram accumulation dispatch. Adds no CPU fence. |
| `JAXE_UPSCALER_AUTO_EXPOSURE=1` | Request automatic exposure even if the title did not request it. Leaving the switch out follows the existing policy. A run that already uses automatic exposure will show no change. |

The precision experiments use sites identified in [Delphinium 4076722e](https://github.com/ranunculoideae/delphinium/blob/4076722edabe/crates/shaders/src/emit/lower.rs). The bloom knee follows the [FEFP experiment](https://github.com/atrawgn/FEFP/blob/3f8d3c38c093/shaders/replace/7c649c422f6208e4.pixel.hlsl). Each translator option enters only the affected program's rules digest. The translator source change itself can trigger an initial cache rebuild. Include both optional final shaders when packaging the release. They live at `shader-replace/soft-bloom/7c649c422f6208e4.pixel.dxil` and `shader-replace/vignette/soft-bloom/7c649c422f6208e4.pixel.dxil`. The standalone irradiance pack stages these files after verifying the historical manifest.

## Measure a run

Read `logs/settings-*.txt` for executable, SHA-256, engine stamp, profile, shader directory, settings and environment. The engine log identifies the final shader file. The [pass inventory](shader-map.csv) maps IDs to stages. Recorded work does not prove GPU completion. Small floating-point resources are exposure candidates only. A matching query fallback does not prove that the lamp consumed that answer.

Capture the same car, headlight color, beam, weather, location, distance and time in each build. Turn off frame generation. Repeat each stationary view after exposure settles. Move around the car separately from panning the camera. Include a lamp behind a pole, a wall, a distant street and a fog pan. A diagnostics build supports `JAXE_CAPTURE`, `JAXE_CAPTURE_FRAMES` and `JAXE_DUMP_TARGETS` for intermediate targets. Repeat without capture to check timing effects.

For SDR PNGs, create a CSV with one rectangular crop per lamp, camera pose and region. Use a separate run name for each repetition and zero-padded frame numbers. Adjust coordinates between poses so the same physical region is measured. Example coordinates below are illustrative.

```csv
run,lamp,angle,region,x,y,width,height,frames
main1,left,0,core,820,514,12,8,front/*.png
main1,left,10,core,827,516,12,8,angle10/*.png
main1,left,0,streak,840,514,48,8,front/*.png
main1,left,10,streak,847,516,48,8,angle10/*.png
```

Run `python tools/measure_optics.py shots.csv > result.csv` with Pillow installed. Include separate halo, ghost, wall and background crops. Mean, temporal standard deviation and head-on ratios use linearized sRGB luminance. Bright pixels use a 0.25 threshold by default. Edge and flat deltas use a fixed first-frame mask. Parity delta compares alternating sequence means. Keep the scene static within a sequence. Tone-mapped PNGs cannot establish HDR radiance.

## Offline checks

* Run `cargo test -p jaxe-game -p jaxe-hle -p jaxe-gpu -p jaxe-shader --lib`, `cargo test -p jaxe-shader --test fog_tile_bounds`, `cargo check -p jaxe --features diagnostics` and `cargo build -p jaxe --release --locked`.
* Run `tools/test_flare_launcher.ps1 -Engine (Resolve-Path target/release/jaxe.exe)` from PowerShell. Tests use disposable INI files. Run `pwsh -NoProfile -STA -File tools/test_lens_effects.ps1` to exercise the WPF controls and the actual launch mapping offscreen.
* Run `python tools/test_optical_shaders.py <local-container-directory> --dxc <path-to-dxc.exe>` with the 89 programs in the inventory. Optionally add `--reference <pre-change-emission-directory>`. The tool validates translated DXIL without replacements, checks exact change sets and inspects optimized multiply guards for the three launcher masks. Local game containers are excluded from this repository.
* For final picture variants use the matching compiler's `dxil.dll` via `JAXE_DXIL`, the built replacement directory via `JAXE_SHADER_REPLACE` and `jaxe translate --validate --list`. Pass `--replacements target/shader-replace` to the shader test to check both vignette choices and both bloom modes.
