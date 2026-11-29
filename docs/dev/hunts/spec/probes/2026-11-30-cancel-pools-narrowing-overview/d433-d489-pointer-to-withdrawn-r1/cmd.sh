#!/bin/sh
# С5 | match | d433-d489-pointer-to-withdrawn-r1
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'рукава сводятся по R1 ниже, литерал берёт `int`' spec/decisions/02-types.md
grep -nF -- 'R1 ОТОЗВАН 2026-10-02 (решение владельца)' spec/decisions/02-types.md
