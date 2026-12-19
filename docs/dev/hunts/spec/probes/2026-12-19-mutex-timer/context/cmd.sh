#!/usr/bin/env bash
set -eu
f=spec/decisions/06-concurrency.md
grep -nF -A5 'Методы `lock()` / `read()` / `write()` и `lock_for` / `read_for` /' "$f"
grep -nF '`write_for` — **запрещены в `realtime { }` блоках**' "$f"
grep -nF '| `Mutex` | `lock_for(d)` | `#realtime` ¹ | ⚠️ W_REALTIME_TRY_LOCK_FOR_TIMER | ✅ |' "$f"
grep -nF '`realtime { }` (D64)** — *(retracted, Plan 113)* заменён на `#realtime fn`.' "$f"
grep -nF '**lock_for**: `#realtime` (no park) + W_REALTIME_TRY_LOCK_FOR_TIMER (timer overhead).' "$f"
