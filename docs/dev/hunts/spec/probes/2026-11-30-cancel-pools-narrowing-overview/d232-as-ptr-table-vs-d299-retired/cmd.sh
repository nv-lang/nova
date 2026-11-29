#!/bin/sh
# С1 | slice | d232-as-ptr-table-vs-d299-retired
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- '| `as_ptr` | `@as_ptr() -> *T`' spec/decisions/02-types.md
grep -nF -- 'ретрактировано по D410; читающая и mutable-перегрузки называются `@ptr()`' spec/decisions/02-types.md
