#!/usr/bin/env bash
# Проба «tsan-cancel-park» под TSan (scripts/tools/tsan-smoke.sh): один отчёт на прогон.
# Выход 0 — прогон дошёл до конца (число отчётов печатается); 1 — не дошёл.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
here="$(cd "$(dirname "$0")" && pwd)"
bash "$ROOT/scripts/tools/tsan-smoke.sh" "$here/p.nv" 2>&1 | grep -E 'rc=|SUMMARY' || exit 1
