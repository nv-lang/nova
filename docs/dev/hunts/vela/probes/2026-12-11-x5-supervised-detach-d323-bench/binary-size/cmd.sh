#!/usr/bin/env bash
# Проба «binary-size» (X5, 2026-12-11): что добавило 12–13 % к бинарнику
# после переделки Vela. Собирает одну программу двумя компиляторами и
# сравнивает размеры символов (`szcmp.py`): новые символы, выросшие, ушедшие.
#   NOVA_PRE_ROOT  — дерево «до» (git archive 91266613e; libuv скопирован
#                    из рабочего дерева, тот же сабмодуль);
#   NOVA_PRE_NOVA  — nova-cli/target/release/nova этого дерева.
# Каждая программа собирается своим компилятором в КОРНЕ своего дерева:
# рантайм берётся из заголовков корня, из которого идёт сборка.
# Выход 0 — оба бинарника собраны.
set -uo pipefail
ulimit -c 0
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория (дерево «после»)}"
PRE_ROOT="${NOVA_PRE_ROOT:?укажи дерево «до»}"
PRE_NOVA="${NOVA_PRE_NOVA:?укажи компилятор дерева «до»}"
HERE="$(cd "$(dirname "$0")" && pwd)"
FIXTURE="spec_tests/conformance/standalone/m2211_2161_supervised_value_deadline.nv"
BIN="$(mktemp -d)"; trap 'rm -rf "$BIN"' EXIT
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
(cd "$PRE_ROOT" && "$PRE_NOVA" build "$FIXTURE" -o "$BIN/old" >/dev/null 2>&1) || { echo "проба: сборка «до» не удалась"; exit 1; }
(cd "$ROOT" && "$ROOT/nova-cli/target/release/nova" build "$FIXTURE" -o "$BIN/new" >/dev/null 2>&1) || { echo "проба: сборка «после» не удалась"; exit 1; }
ls -la "$BIN/old" "$BIN/new" | awk '{print $5, $9}'
size "$BIN/old" "$BIN/new"
python3 "$HERE/szcmp.py" "$BIN/old" "$BIN/new"
