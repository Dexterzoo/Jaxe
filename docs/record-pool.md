# Draw-record exhaustion

On Series 1.0.2.1, two workers can see a free record and race for the
last slot. Jaxe still defers a rebuild if the initial check sees an empty
pool. If allocation fails after that check, Jaxe gives the worker its own
48-byte write destination and publishes the title's missing-record index.
The affected draw can temporarily lack textures until the set is rebuilt.

The fallback adapts sanleesam's [VODKA #3802](https://github.com/skuza-oss/vodka/pull/3802).
Installation requires the supported image hash and the expected instruction
bytes. Look for `record48: allocation guard installed` at startup. A log
line containing `record48: allocation lost` confirms the fallback ran.
The warning appears on the first failure and at powers of two thereafter.

## Capacity

Jaxe requests **40,000 records by default**, matching VODKA. The per-frame
return list limits the pool to that size. The pool grows from 20,000 only
in the recognized layout, using 960,000 additional bytes within memory the
title already reserved. Check for `record48: pool expanded` and the
effective count. An unrecognized layout keeps the original capacity.

To override the default, add a setting in Extra and restart.

- `JAXE_RECORD_POOL=20000` keeps the original capacity with the guard active.
- `JAXE_RECORD_POOL=30000` selects an intermediate capacity.
- `JAXE_RECORD_POOL=0` disables the new guard and expansion. Jaxe's earlier
  retry remains active.

Positive values are limited to 20,000 through 40,000. Removing the override
restores the default on restart. Blank or invalid input also uses 40,000.

## Verification

Run `cargo test --locked -p jaxe --bin jaxe -- heap_events::records::tests::`.
The fixture exercises the final store with a valid record and eight workers
that missed the last slot. It also checks the capacity limits and rejection
of unexpected layouts.

For a gameplay check, load the affected mission from an isolated copy of
the save and walk back to the car after Tyrone. Check for the write fault
at `+0x4f3fc13`, inspect textures through the next rebuild, then repeat
an ordinary drive. Record the profile, effective capacity, and which of
the two checks ran. A run with neither warning cannot confirm recovery.
