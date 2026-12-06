#!/usr/bin/env bash
# scripts/guards/check-packages-sweep.sh
# Основание: реестр 221.1 №1964.
# Спутниковые пакеты собираются и проходят тесты тулчейном ЭТОЙ монорепы.
#
# ДОМ И ОСНОВАНИЕ: релиз oracle-v0.1.3 (2026-11-08) проверялся на примерах,
# conformance, std и одном внешнем продукте — но НЕ на спутниковых пакетах
# (nova-http/tls/compress/bignum/polaris/…); владелец спросил «а ты что не
# проверяешь новую версию компилятора на всех пакетах Нова?» — и был прав:
# пакеты — первые потребители тулчейна. Страж закрывает класс: соседние
# чекауты /../nova-*/ с nova.toml прогоняются `nova test src` бинарём
# ЭТОГО дерева (env-рецепт pins std/rt/gc на монорепу — как smoke
# claude-limits).
#
# ДЕГРАДАЦИЯ (осознанная): соседних чекаутов может не быть (CI клонирует
# только монорепу) — страж печатает «судить нечего» и зелёнеет НЕ молча:
# список проверенных и пропущенных пакетов всегда виден в выводе. Полный
# локальный гейт и релизный чек-лист получают полный свип.
#
# Запуск: scripts/guards/check-packages-sweep.sh <корень репо> [соседия]
#   <корень>   — корень монорепы (бинарь nova-cli/target/release/nova);
#   [соседия]  — каталог с чекаутами пакетов (по умолчанию родитель корня).
set -uo pipefail
ROOT="${1:-.}"
PKGS_ROOT="${2:-$(cd "$ROOT/.." && pwd)}"
cd "$ROOT" || { echo "check-packages-sweep: FAIL — нет корня $ROOT" >&2; exit 1; }

BIN="$ROOT/nova-cli/target/release/nova.exe"
[ -x "$BIN" ] || BIN="$ROOT/nova-cli/target/release/nova"
if [ ! -x "$BIN" ]; then
    echo "check-packages-sweep: FAIL — нет собранного nova (nova-cli/target/release/nova); свип пакетов требует бинарь" >&2
    exit 1
fi

# Env-рецепт: пакеты не тянут собственный тулчейн — std/rt/gc от монорепы
# (тот же контракт, что у claude-limits: рантайм-архивы кэшируются в $ROOT/target).
export NOVA_CG_INCLUDE="$ROOT/compiler-codegen"
export NOVA_STD_PATH="$ROOT/std"
export NOVA_RT_DIR="$ROOT/compiler-codegen/nova_rt"
if [ -d "$ROOT/target/gc-cache" ]; then
    export NOVA_GC_LIB_DIR="$ROOT/target/gc-cache"
    export NOVA_GC_INCLUDE_DIR="$ROOT/target/gc-cache/include"
fi

# nova-compress worker for the owned-decode lanes (the package itself and
# its consumers, e.g. nova-http 0.3.2+): the tests refuse to guess and panic
# without COMPRESS_WORKER_EXE (by design -- see decompress_owned_test.nv).
# Build the worker from the neighbouring checkout once, exactly like the
# package gates do; without the checkout the lanes judge nothing here anyway.
if [ -z "${COMPRESS_WORKER_EXE:-}" ] && [ -d "$PKGS_ROOT/nova-compress/src/worker" ]; then
    # The Linux pin rejects group/world-writable executables. Limit the
    # fresh build's umask and normalize an output reused from an earlier build.
    if ( umask 022; cd "$PKGS_ROOT/nova-compress" &&
         "$BIN" build src/worker/main.nv -o target/decode-worker >/dev/null 2>&1 ); then
        for w in "$PKGS_ROOT/nova-compress/target/decode-worker" "$PKGS_ROOT/nova-compress/target/decode-worker.exe"; do
            [ -f "$w" ] && [ ! -L "$w" ] || continue
            chmod go-w "$w" || continue
            export COMPRESS_WORKER_EXE="$w"
            break
        done
    fi
    [ -n "${COMPRESS_WORKER_EXE:-}" ] && echo "  note: compress worker built for owned-decode lanes: $COMPRESS_WORKER_EXE"         || echo "  note: compress worker build FAILED -- owned-decode lanes will report it" >&2
fi

checked=0; skipped=0; failed=0
for toml in "$PKGS_ROOT"/nova-*/nova.toml; do
    [ -f "$toml" ] || continue
    pkg_dir=$(dirname "$toml")
    pkg=$(basename "$pkg_dir")
    if [ "$pkg" = "nova-cairo" ]; then
        echo "  SKIP $pkg (пакет не завершён, исключён из релизного свипа по решению владельца)"
        skipped=$((skipped+1))
        continue
    fi
    # src/ — канон пакетов; без него тестить нечего (пропуск с печатью).
    if [ ! -d "$pkg_dir/src" ]; then
        echo "  SKIP $pkg (нет src/)"
        skipped=$((skipped+1)); continue
    fi
    rc=0
    # nova-polaris (2026-11-10): ws_upgrade needs a real-socket deadline - the
    # suite is 50/50 PASS at --timeout 600; the runner default (116s) killed
    # it under full-suite contention, which read as a package FAIL.
    # nova-compress: src/worker/main.nv is a fail-closed BINARY entry (exit 71
    # without the worker protocol on stdin), not a test -- the package gate
    # runs the *_test files explicitly; a bare `nova test src` would execute
    # the worker as a CU and read its designed exit as a failure, while
    # --filter matches test NAMES, not paths. Use the gate's own form.
    if [ "$pkg" = "nova-compress" ]; then
        out=$(cd "$pkg_dir" && timeout 900 "$BIN" test src/*_test.nv --timeout 600 --jobs 2 2>&1) || rc=$?
    else
        out=$(cd "$pkg_dir" && timeout 900 "$BIN" test src --timeout 600 --jobs 2 2>&1) || rc=$?
    fi
    if [ "$rc" -eq 124 ]; then
        echo "  FAIL $pkg (СНЯТ ПРЕДЕЛОМ 900с: вердикта нет — тест-раннер убит, предмет не судился)" >&2
        failed=$((failed+1)); continue
    fi
    line=$(printf '%s\n' "$out" | grep -aE '^PASS: ' | tail -1)
    if [ "$rc" -eq 0 ] && [[ "$line" =~ ^PASS:[[:space:]]+[1-9][0-9]*[[:space:]]+FAIL:[[:space:]]+0([[:space:]]|$) ]]; then
        echo "  ok   $pkg ($line)"
        checked=$((checked+1))
    else
        echo "  FAIL $pkg (exit $rc; ${line:-нет PASS-строки}; хвост вывода ниже)" >&2
        printf '%s\n' "$out" | grep -aE '^(CC-FAIL|CODEGEN-FAIL|RUN-FAIL|TIMEOUT|NEG-[A-Z-]+)' | head -3 >&2
        failed=$((failed+1))
    fi
done

echo "check-packages-sweep: проверено $checked, пропущено $skipped, отказов $failed"
[ "$failed" -eq 0 ] || { echo "check-packages-sweep FAIL: пакеты падают на этом тулчейне" >&2; exit 1; }
if [ "$checked" -eq 0 ]; then
    # Registry 221.1 No.2147: two lines, two readers. The first is the
    # machine form gate.sh reads (`ok:` -- the sweep did not fall, and on a
    # machine without sibling packages that is all it can say); the second
    # is for the human and names the degradation by its own word. One line
    # with "ok (деградация)" was read by neither: the gate did not recognize
    # an ok line and stopped at the early rubric.
    echo "check-packages-sweep ok: свип не судился -- 0 пакетов под рукой (см. DEGRADED)"
    echo "check-packages-sweep DEGRADED: соседних пакетов под рукой нет -- приёмка пакетов на этом тулчейне НЕ доказана; полный свип -- в локальном полном гейте" >&2
    exit 0
fi
echo "check-packages-sweep ok: все проверенные пакеты зелёные на этом тулчейне"
