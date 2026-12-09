#!/usr/bin/env bash
# Пробы отчёта 2026-12-09-windows: Windows (MSVC), переделка Vela.
#
#   cmd.sh                          три носителя исправленных разрывов платформ
#   cmd.sh <фикстра>                один носитель корпуса через штатный раннер
#   cmd.sh build-run:<проба>        мини-программа каталога <проба>: nova build и запуск
#
# Носители — гости из spec_tests/conformance/standalone (копии лежат рядом с
# их cmd.sh); гоняется фикстура корпуса тем же именем. Выход 0 — ожидаемое
# поведение (носитель зелёный / наследственный дефект воспроизведён); 1 — иное;
# 2 — не Windows или нет среды.
# Среда: VsDevCmd.bat уже вызвана (нужны cl.exe и link.exe в PATH), собранный
# nova-cli/target/release/nova.exe. Кэш выключен: заголовки рантайма попадают в
# тестовые бинарники напрямую, и кэш сборки их смены не замечает.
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

run_carrier() {
  local f="$1"
  echo "== $f"
  local out
  out="$("$NOVA" test spec_tests --filter "$f" --toolchain msvc --full 2>&1)"
  echo "$out" | grep -a '^PASS \|^FAIL \|TIMEOUT\|NEG-\|^PASS:' | cut -c1-200
  if echo "$out" | grep -a -q '^PASS: 1  FAIL: 0'; then return 0; fi
  echo "RED: $f"
  return 1
}

# Мини-программа: сборка standalone и запуск с пределом. Аргументы: проба,
# ожидаемый код (124 = не вышла за предел), подстрока вывода.
run_built() {
  local probe="$1" want_rc="$2" want_text="$3"
  local src outdir bin out rc
  src="$(ls "$HERE/$probe/"*.nv 2>/dev/null | head -1)"
  outdir="$(mktemp -d "${TMPDIR:-/tmp}/nova-probe-XXXXXX")" || return 2
  bin="$outdir/$probe.exe"
  echo "== $probe"
  if ! "$NOVA" build "$src" --toolchain msvc -o "$bin" > "$outdir/build.log" 2>&1; then
    echo "сборка не удалась:"; tail -5 "$outdir/build.log" | cut -c1-200
    rm -rf "$outdir"; return 2
  fi
  out="$(NOVA_GC_INCREMENTAL=0 timeout 20 "$bin" 2>&1)"; rc=$?
  echo "$out" | head -3 | cut -c1-200
  rm -rf "$outdir"
  echo "код выхода: $rc (ожидается $want_rc)"
  [ "$rc" -eq "$want_rc" ] || return 1
  case "$out" in *"$want_text"*) return 0 ;; esac
  return 1
}

case "${1:-}" in
  "")
    rc=0
    # Носитель | что было на дереве, где дефект жив
    # mutex_unlock_removes_waiter | разрывы 1–3: CC-FAIL, рантайм не собирался
    # mutex_cancel_mask_handoff    | разрыв 4: TIMEOUT, файбер не мог взять слово cv->mu
    # thread_waiter_bounded        | разрыв 5: VIOLATION, нулевое CPU прочитано как замок
    for f in mutex_unlock_removes_waiter mutex_cancel_mask_handoff thread_waiter_bounded; do
      run_carrier "$f" || rc=1
    done
    ;;
  build-run:*)
    probe="${1#build-run:}"
    rc=0
    case "$probe" in
      interp-overflow-msvc) run_built "$probe" 101 "integer overflow: +" || rc=$? ;;
      panic-parked-child)   run_built "$probe" 124 "" || rc=$? ;;
      *) echo "cmd.sh: неизвестная проба $probe"; rc=2 ;;
    esac
    [ "$rc" -ne 1 ] || { echo "не воспроизведено: $probe"; rc=1; }
    ;;
  *)
    run_carrier "$1" && rc=0 || rc=1
    ;;
esac
echo "cmd.sh: exit ${rc:-0}"
exit "${rc:-0}"
