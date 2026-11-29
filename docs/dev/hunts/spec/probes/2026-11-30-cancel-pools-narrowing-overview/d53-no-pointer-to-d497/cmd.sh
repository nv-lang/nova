#!/bin/sh
# С1 | fntypes | d53-no-pointer-to-d497
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- '(амендмент D53/D72, 2026-11-19)' spec/decisions/02-types.md
grep -nF -- '## D53. Унификация: `protocol` под `type`, `protocol` как kind-токен' spec/decisions/02-types.md
