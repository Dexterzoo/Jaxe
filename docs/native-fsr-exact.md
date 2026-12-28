# Native FSR 4 Exact

Graphics > Upscaling > Native FSR 4 Exact is an opt-in launcher setting for RX 6000 and RX 7000 cards. It defaults to Off. It works independently of the AMD-NR Suite. Jaxe does not distribute or automatically install the modified upscaler.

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

Select FSR and Auto or 4.1, enable Native FSR 4 Exact and restart. AMD-NR takes precedence even if setup is cancelled. Switch AMD-NR off to resume the saved native preference. OptiScaler, recovery, other GPUs and FSR 3.1 launches use the standard directory. Runtime folder changes require a restart, including after changing version through F10.

Check the launch summary for the requested family, then confirm the FidelityFX loader directory and selected provider in the engine log. A request alone does not establish that the driver used Exact. To revert, switch Native FSR 4 Exact off and restart.
