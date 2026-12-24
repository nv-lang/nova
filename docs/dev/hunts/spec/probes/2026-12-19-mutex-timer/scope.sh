#!/usr/bin/env bash
set -eu
git grep -nE '(^|[^[:alnum:]_])(try_)?lock_for([^[:alnum:]_]|$)|W_REALTIME_TRY_LOCK_FOR_TIMER' -- ':(glob)spec/*.md' ':(glob)spec/decisions/*.md'
git grep -nF '2501 |' -- docs/plans/221.1-bug-sweep.md
git grep -nF 'W_REALTIME_TRY_LOCK_FOR_TIMER' -- 'docs/plans/103.6*.md'
grep -nF -A3 'Признак успеха `try_lock` или `lock_for`' spec/decisions/06-concurrency.md
grep -nF -A5 '| `Mutex.lock` | `MutexGuard`' spec/concurrency{,.ru}.md
