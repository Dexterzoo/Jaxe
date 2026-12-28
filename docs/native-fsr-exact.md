# Native FSR 4 Exact

Graphics > Upscaling > Native FSR 4 Exact defaults to **Auto**. It selects Exact on RX 6000 and RX 7000 cards when a matching runtime is installed. Other cards keep the standard runtime. It works independently of the AMD-NR Suite. Jaxe does not distribute or automatically install the modified upscaler.

## Runtime layout

Use only a separately reviewed runtime. A matching SHA-256 verifies file identity but cannot establish safety or compatibility. The launcher recognizes the full Exact variant from [Cyboman’s November 22 release](https://github.com/zgauthier2000/fsr4-shader-performance-overrides/releases/tag/dll-2026-11-22). Lite and Lossy are excluded.

The directory is `bin\fsr-exact\rx6000` or `bin\fsr-exact\rx7000` according to the GPU. It must contain exactly three regular files.

| File | Expected contents |
| --- | --- |
| amd_fidelityfx_loader_dx12.dll | Identical to the current copy in bin\fsr |
| amd_fidelityfx_framegeneration_dx12.dll | Identical to the current copy in bin\fsr |
| amd_fidelityfx_upscaler_dx12.dll | The matching GPU archive's exact/ file |

Keep bin\fsr intact. Recheck both companions after updates. Missing or mismatched files select stock before launch. The launcher cannot recover automatically from a DLL failure after startup.

## Selection and verification

Select FSR and Auto or 4.1, leave Native FSR 4 Exact on Auto and restart. On applies the same checks and also reports an absent pack in the launch summary. Off keeps the standard runtime even if a matching pack is present. AMD-NR takes precedence even if setup is cancelled. Switch AMD-NR off to resume the saved native preference. OptiScaler, recovery, other GPUs and FSR 3.1 launches use the standard directory. Runtime folder changes require a restart, including after changing version through F10.

Check the launch summary for the requested family, then confirm the FidelityFX loader directory and selected provider in the engine log. A request alone does not establish that the driver used Exact. To revert, switch Native FSR 4 Exact off and restart.

## Trying FSR 4.1.2 Lite

Choose **Graphics > Upscaling > Upscaler > FSR 4.1.2 Lite (Experimental)** and restart. Lite asks the bundled OptiScaler for the smaller INT8 model. The saved FSR version and Exact preference resume when you select FSR again. Quality and sharpening remain independent.

Use Home to check the model in OptiScaler. Look for Lite or FSR4L-i8. Seeing FSR 4.1 alone does not confirm Lite. The bundled configuration lists Lite for the Vulkan driver runtime. Availability through DirectX 12, image quality and performance are unverified.

Other proxy modes and Native Mochi take priority. Missing launcher components leave regular FSR selected. A manual OptiScaler installation keeps its own settings. To revert, select FSR and restart.
