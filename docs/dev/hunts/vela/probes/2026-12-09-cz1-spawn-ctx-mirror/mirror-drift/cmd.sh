#!/usr/bin/env bash
# Проба «зеркало раскладки spawn-контекста»: взять сгенерированный C фикстуры-гостьи из дерева
# $NOVA_REPO_ROOT и проверить, что зеркало NovaSpawnCtxBase проверяет само себя.
# Считает зелёной стороной: (1) в сгенерированном C есть проверка; (2) он компилируется;
# (3) каждая из двух порч зеркала (перестановка _nova_park_state и schedlink; пропуск
# _nova_cancel_deadline_ns) НЕ компилируется, и диагностика называет сдвинутое поле.
# Всё остальное — красная: на дереве без самопроверки порченное зеркало компилируется молча,
# и рантайм пишет через чужое смещение. Код выхода: 0 — зелёная, 1 — красная, 2 — проверки в дереве нет.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
W="$(mktemp -d)"; trap 'rm -rf "$W"' EXIT
STAMP="$W/stamp"; sleep 1; touch "$STAMP"
UV="$(pkg-config --cflags libuv 2>/dev/null)"
CC_FLAGS=(-fsyntax-only -w -DNOVA_USE_LIBUV=1 -I "$ROOT/compiler-codegen" $UV)

env NOVA_CACHE=0 "$ROOT/nova-cli/target/release/nova" build --keep-artifacts \
    "$ROOT/spec_tests/conformance/standalone/fiber_park_until.nv" -o "$W/probe" >"$W/build" 2>&1 \
    || { echo "проба: сборка не удалась"; exit 1; }
C="$(find /tmp -maxdepth 3 -path '/tmp/nova_tests-*/build-*/*.c' -newer "$STAMP" 2>/dev/null | head -1)"
[ -n "$C" ] || { echo "проба: сгенерированный C не найден"; exit 1; }

grep -q 'NOVA_SPAWN_CTX_MIRROR_CHECK(NovaSpawnCtx_' "$C" || {
    echo "дерево без самопроверки зеркала: проверка в сгенерированном C отсутствует"; exit 2; }
cc "${CC_FLAGS[@]}" "$C" 2>/dev/null || { echo "проверка краснит на верном зеркале"; exit 1; }
echo "верное зеркало: компилируется"

# Обе порчи — в первом зеркале (typedef, где объявлен _nova_fiber_state).
porch() { # $1 — имя, $2 — ожидаемое в диагностике поле, остальное — скрипт порчи на awk
    local name="$1" want="$2"; shift 2
    awk "$*" "$C" > "$W/porch.c"
    cmp -s "$C" "$W/porch.c" && { echo "$name: порча не изменила C"; return 1; }
    if cc "${CC_FLAGS[@]}" "$W/porch.c" >"$W/diag" 2>&1; then
        echo "$name: порченное зеркало компилируется молча"; return 1; fi
    grep -q "drifted at $want" "$W/diag" || { echo "$name: компиляция красна, но поле $want не названо"; return 1; }
    echo "$name: не компилируется, названо поле $want"
}
bad=0
porch "перестановка _nova_park_state и schedlink" _nova_park_state '
    /    nova_atomic_int _nova_park_state;/ && !s { getline nx; print nx; print; s = 1; next }
    /    mco_coro\* schedlink;/ && s == 1 && !d { d = 1; next }
    { print }' || bad=$((bad+1))
porch "пропуск _nova_cancel_deadline_ns" _nova_park_state '
    /    int64_t _nova_cancel_deadline_ns;/ && !d { d = 1; next }
    { print }' || bad=$((bad+1))
[ $bad -eq 0 ]
