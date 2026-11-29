#!/bin/sh
# С1 | pools | d138-pool-at-start-no-pointer-to-d502
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'пул поднимается по спросу в пределах' spec/decisions/06-concurrency.md
grep -nF -- 'пул материализуется на старте процесса, не на первом' spec/decisions/06-concurrency.md
