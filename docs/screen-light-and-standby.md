# Experimental ray standby and screen lighting

All three switches default off. Remove them to return to the existing paths.

- With RT on, enable `JAXE_RT_STANDBY_MIXED=1` and leave standby enabled. Toggle ray queries in F10 → Quick. Eligible rebuildable work can pause inside a mixed batch. Repeated destinations and retained top-level dependencies keep the batch intact. One-shot geometry, post-build writes and compaction stay live. The next compatible request rebuilds a retired destination from fresh inputs. No stale geometry pointers are replayed.
- With `JAXE_RT=off`, `JAXE_EMPTY_GATHER=1` skips known indirect probe gathers only when the maximum command count is zero. Check the log for actual skips. Nonzero maxima, unknown shaders and GPU-provided counts alone cannot justify a skip.
- With `JAXE_RT=off`, try `JAXE_SCREEN_LIGHT=1` and set `JAXE_NO_RT_LIGHTING` to low, medium or high. Low gathers nearby colors, medium adds a mirrored screen sample and high adds a haze approximation. These are screen effects. There is no material, geometry or offscreen visibility information. Watch for halos and effects on the HUD.
- The pass uses a separate compute queue between two graphics submissions. Only private buffers cross queues. Requires a native presentation slot, hardware compute, a single unscaled 8-bit SDR plane and at most 4096 × 2160. Up to three slots each use two aligned four-byte-per-pixel buffers. Unsupported frames retain ordinary presentation. Check the log for slot creation.

Validate pause and resume across streaming, compare captures during motion and check memory and frame times. No speed or visual improvement has been established.
