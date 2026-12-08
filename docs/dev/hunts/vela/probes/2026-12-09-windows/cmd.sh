#!/usr/bin/env bash
# Пробы отчёта 2026-12-09-windows: три носителя разрывов платформ Windows (MSVC)
# переделки Vela. Носители — гостевые фикстуры корпуса, запуск через штатный раннер.
# Выход 0 — все три зелёные; 1 — есть красный носитель; 2 — не Windows.
# Среда: VsDevCmd.bat уже вызвана (нужны cl.exe и link.exe в PATH), собранный
# nova-cli/target/release/nova.exe. Кэш выключен: заголовки рантайма попадают
# в тестовые бинарники напрямую, и кэш сборки их смены не замечает.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../../../../.." && pwd)"
NOVA="$ROOT/nova-cli/target/release/nova.exe"

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) ;;
  *) echo "cmd.sh: только Windows (MSVC)"; exit 2 ;;
esac
if ! command -v cl.exe >/dev/null 2>&1 && ! command -v cl >/dev/null 2>&1; then
  echo "cmd.sh: cl.exe не найден — вызовите VsDevCmd.bat -arch=x64"
  exit 2
fi
[ -x "$NOVA" ] || NOVA="nova"
cd "$ROOT" || exit 2

export NOVA_GC_INCREMENTAL=0
export NOVA_CACHE=0
rc=0
# Носитель | что было на дереве, где дефект жив
# mutex_unlock_removes_waiter | разрывы 1–3: CC-FAIL, рантайм не собирался
# mutex_cancel_mask_handoff    | разрыв 4: TIMEOUT, файбер не мог взять слово cv->mu
# thread_waiter_bounded        | разрыв 5: VIOLATION, нулевое CPU прочитано как замок
for f in mutex_unlock_removes_waiter mutex_cancel_mask_handoff thread_waiter_bounded; do
  echo "== $f"
  out="$("$NOVA" test spec_tests --filter "$f" --toolchain msvc --full 2>&1)"
  echo "$out" | grep -a '^PASS \|^FAIL \|TIMEOUT\|NEG-\|^PASS:' | cut -c1-200
  if ! echo "$out" | grep -a -q '^PASS: 1  FAIL: 0'; then
    echo "RED: $f"
    rc=1
  fi
done
echo "cmd.sh: exit $rc"
exit "$rc"
