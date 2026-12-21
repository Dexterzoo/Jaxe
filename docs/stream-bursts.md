# Aiming and shootout streaming

The renderer prepares for bursts of buffer and texture work when you raise a weapon, look through the sights or enter a busy shootout. This targets the aiming part of [Jaxe issue 12](https://github.com/JaxeMaster/Jaxe/issues/12). The changes apply whenever the renderer encounters that work, including outside combat.

## How to compare

The changes are **on by default** in builds containing this patch. To turn the group off, set `JAXE_AIM_STREAMING=0` or `off` in the environment that starts Jaxe and relaunch. Remove the variable and restart to restore the default. The runtime reads the switch once and logs the selected state. It adds no saved preference.

## What to check

- A heap pass collects the buffer range it just refreshed. It skips requeueing its own refresh of an existing buffer. Actual descriptor writes, frees and changes in buffer membership still need a visit.
- On devices using packed direct GPU uploads, one background thread prepares up to 64 fresh 256 KiB heaps (16 MiB total). It checks for at least 256 MiB of local budget remaining after each proposed allocation. Missing budget information stops replenishment. If no heap is ready the caller uses the usual synchronous allocation. Consumed heaps never go back to the reserve.
- A graphics submission first queues all copies. It publishes exchanges in order, at most 128 at a time under the registry lock. It releases that lock before notifying descriptor staging or updating mip state. Pending exchanges behind the submitted one must remain pending.
- After publication, each distinct texture handle contributes its current slots once. Remaking a slot still consults its live descriptor. Texture mirrors and per-offset copies run as usual. Retirement still holds each upload resource until its original fence.
- A heap pass can use a longer contiguous history to identify changed ranges. A missing interval still forces the conservative walk. A single view revalidates after 4,096 changes. The longer history may cost extra time and space when changes are dense.
- The periodic `stream burst work` log counts handles in grouped submissions, redundant upload references released, slots visited, and heap queries served beyond the standard history. These counts establish which paths ran. Use frame times to judge the result.

## Reproduction

Use the same executable and a fresh copy of the same offline save for each launch. Keep the camera, loadout, shader workers, mods, GPU settings, cap and cache state matched. Compare disabled and enabled in two ABBA blocks. Separate traces and captures from timing.

1. In third person, aim without firing and release repeatedly. Compare the first second after each press with the held view.
2. In first person, hold aim. Alternate regular aim and looking through the sights using right-stick click (C with the default keyboard mapping). Score entry and exit separately.
3. Compare hip-fire, aimed bursts and incoming fire. Verify ammo consumption. Separate a quiet location from a police encounter or a scripted mission.
4. Check for late or black textures, missing draws, wrong weapon views, stalls and increased memory use. Include the matched warm drive and memory pressure checks before considering a default change.

## Prior work

[VODKA v0.6.2](https://github.com/skuza-oss/vodka/blob/v0.6.2/CHANGELOG.md) measured repeated zooms with texture caching and batched updates. Its [test description](https://github.com/skuza-oss/vodka/issues/680#issuecomment-7647200195) excludes shooting. [Kestrel-Next v0.17.0](https://github.com/niansi12580/kestrel-next/releases/tag/v0.17.0) grouped descriptor work and reduced redundant references. [Vodka-RDNA](https://github.com/VGLALALA/vodka-rdna/commit/c5764df12f19c0eec388a209ee43556e255568e4) explored buffer-view preparation during weapon draws.

[VODKA #1249](https://github.com/skuza-oss/vodka/pull/1249) credits TreXito's LarpCity work on redundant buffer notifications. Jaxe identifies the heap pass explicitly and keeps its existing serial view ordering. The texture path uses Jaxe's registry and submission fences. The changes leave the decoded-file cache, shader worker count, graphics settings and camera behavior alone. Upstream measurements do not establish an FPS improvement in Jaxe.
