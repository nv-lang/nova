#!/usr/bin/env bash
# Пробы отчёта 2026-12-09-tl-park-unlock-tls-slot: TLS-слот отложенного отпирания.
#
#   cmd.sh                  все четыре клетки: инструкции вокруг каждого вызова mco_yield
#   cmd.sh <клетка>         одна клетка: release | mtu | dev | gcc
#
# Вопрос пробы: переживает ли адрес пары `_nova_park_unlock_fn/_arg` переключение
# потока, то есть вычислен ли он ДО `mco_yield` в `nova_gopark` и использован ли
# ПОСЛЕ него (обнуление после возобновления, nova_sched.h:541-542). Если после
# вызова стоит `%fs:`-относительная запись или пересчёт от `%fs:0x0` — адрес
# читается у текущего потока, и класс №1988 для этой пары в этой сборке не жив.
#
# Клетки: release — clang -O2 (режим по умолчанию `nova test --mode release`);
# mtu — она же с NOVA_MULTI_TU=1; dev — без оптимизации; gcc — `--toolchain gcc`.
# Фикстура — копия фикстуры незалитого коммита 396af6cc6 (лежит рядом как
# `.nv.txt`); на время прогона она кладётся в корпус и по выходе снимается.
# Собранный компилятор: nova-cli/target/release/nova. Кэш выключен: заголовки
# рантайма попадают в тестовые бинарники напрямую.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../../../../../.." && pwd)"
NOVA="${NOVA_REPO_ROOT:-$ROOT}/nova-cli/target/release/nova"
NAME=nvchan_park_unlock_tls_slot_stress
FX="$ROOT/spec_tests/conformance/standalone/$NAME.nv"
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
MARK="$(mktemp)"
placed=0
cleanup() { [ "$placed" = 1 ] && rm -f "$FX"; rm -f "$MARK"; }
trap cleanup EXIT

cell() {
  local n="$1" envv="" flags="--mode release"
  case "$n" in
    release) ;;
    mtu) envv="NOVA_MULTI_TU=1" ;;
    dev) flags="--mode dev" ;;
    gcc) flags="--mode release --toolchain gcc" ;;
    *) echo "cmd.sh: неизвестная клетка $n"; return 2 ;;
  esac
  echo "===== cell $n"
  cp "$HERE/$NAME.nv.txt" "$FX" && placed=1
  touch "$MARK"
  env $envv "$NOVA" test spec_tests --filter "$NAME" $flags --keep-artifacts --timeout 60 2>&1 \
    | grep -a '^PASS \|^FAIL ' | cut -c1-160
  local bin
  bin="$(find /tmp -maxdepth 3 -name "$NAME" -type f -newer "$MARK" 2>/dev/null | head -1)"
  [ -n "$bin" ] || { echo "  бинарник не найден"; return 1; }
  objdump -d --no-show-raw-insn "$bin" | grep -n 'call.*<mco_yield>'
  objdump -d --no-show-raw-insn "$bin" > "$HERE/.listing.$n.asm"
  while read -r ln; do
    sed -n "$((ln-5)),$((ln+4))p" "$HERE/.listing.$n.asm" | sed 's/^/    /'
    echo "    ----"
  done < <(grep -n 'call.*<mco_yield>' "$HERE/.listing.$n.asm" | cut -d: -f1)
  rm -f "$HERE/.listing.$n.asm"
  echo
}

rc=0
if [ $# -gt 0 ]; then cell "$1" || rc=$?
else for n in release mtu dev gcc; do cell "$n" || rc=$?; done; fi
exit "$rc"
