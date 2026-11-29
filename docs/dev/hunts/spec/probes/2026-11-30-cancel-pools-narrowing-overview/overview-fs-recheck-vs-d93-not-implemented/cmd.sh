#!/bin/sh
# С3 | recheck | overview-fs-recheck-vs-d93-not-implemented
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'Channel selection and asynchronous filesystem waits recheck readiness' spec/overview.md
grep -nF -- '🟡 **std/fs IO** (Plan 18+) — ASYNC stop_cb, ждёт реализации.' spec/decisions/06-concurrency.md
