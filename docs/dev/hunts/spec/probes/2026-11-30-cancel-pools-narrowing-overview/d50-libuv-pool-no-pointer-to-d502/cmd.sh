#!/bin/sh
# С1 | pools | d50-libuv-pool-no-pointer-to-d502
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'работа исполняется в пуле Nova, растущем по спросу; libuv фиксирует размер' spec/decisions/06-concurrency.md
grep -nF -- 'Bootstrap-runtime реализует `blocking { }` через **libuv threadpool**' spec/decisions/06-concurrency.md
