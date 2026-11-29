#!/bin/sh
# С4 | index | plan281-second-criterion-5-vs-d470
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- '`x.ordinal() >= 0`.' docs/plans/281-typed-index-vec.md
grep -nF -- 'Закон неотрицательности `x.ordinal() >= 0` действует ТОЛЬКО для позиций' spec/decisions/03-syntax.md
