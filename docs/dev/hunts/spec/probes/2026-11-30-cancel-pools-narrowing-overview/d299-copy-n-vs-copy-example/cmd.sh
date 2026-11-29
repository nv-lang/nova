#!/bin/sh
# С5 | slice | d299-copy-n-vs-copy-example
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- '`other.len()` в `RawMem.copy_n`' spec/decisions/02-types.md
grep -nF -- 'RawMem.copy(other.as_ptr() as *u8' spec/decisions/02-types.md
