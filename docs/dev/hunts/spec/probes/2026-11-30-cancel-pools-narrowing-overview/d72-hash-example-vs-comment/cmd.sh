#!/bin/sh
# С5 | protocols | d72-hash-example-vs-comment
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'Hash требует только @hash (std/prelude/protocols.nv)' spec/decisions/02-types.md
grep -nF -- 'fn User @equal(other Self) -> bool => @id == other.id' spec/decisions/02-types.md
