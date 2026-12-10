#!/usr/bin/env bash
# Пробы отчёта 2026-12-09-tl-park-unlock-tls-slot: сайты Drain (fibers.h:2969-2974).
#
#   cmd.sh [клетка: release (по умолчанию) | mtu | dev | gcc]
#
# Вопрос пробы: где адрес пары ВЫНЕСЕН из цикла и держится через вызовы mco_resume
# (callee-saved регистр или слот стека), и исполняется ли такая функция на стеке
# файбера. Печатаются функции, где перед call есть `lea <смещение пары>(%rax),%rXX`
# либо загрузка `%fs:0x0` в той же базовой последовательности. Сохранённый листинг
# drain-listing.txt снят клангом release на дереве 67a6b0a4b.
# Смещения пары в бинарнике берутся из таблицы символов и заголовка TLS.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../../../../../.." && pwd)"
NOVA="${NOVA_REPO_ROOT:-$ROOT}/nova-cli/target/release/nova"
NAME=nvchan_park_unlock_tls_slot_stress
FX="$ROOT/spec_tests/conformance/standalone/$NAME.nv"
CELL="${1:-release}"
envv=""; flags="--mode release"
case "$CELL" in
  release) ;;
  mtu) envv="NOVA_MULTI_TU=1" ;;
  dev) flags="--mode dev" ;;
  gcc) flags="--mode release --toolchain gcc" ;;
  *) echo "cmd.sh: неизвестная клетка $CELL"; exit 2 ;;
esac
export NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0
MARK="$(mktemp)"; placed=0
cleanup() { [ "$placed" = 1 ] && rm -f "$FX"; rm -f "$MARK"; }
trap cleanup EXIT
cp "$HERE/../gopark-yield-asm/$NAME.nv.txt" "$FX" && placed=1
touch "$MARK"
env $envv "$NOVA" test spec_tests --filter "$NAME" $flags --keep-artifacts --timeout 60 2>&1 \
  | grep -a '^PASS \|^FAIL ' | cut -c1-160
BIN="$(find /tmp -maxdepth 3 -name "$NAME" -type f -newer "$MARK" 2>/dev/null | head -1)"
[ -n "$BIN" ] || { echo "cmd.sh: бинарник не найден"; exit 3; }
echo "===== cell $CELL"
objdump -d --no-show-raw-insn "$BIN" | awk '
  /^[0-9a-f]+ <.*>:$/ { fn = $2; next }
  /call.*<mco_resume>/ { if (held != "") yield[fn]++; next }
  /%fs:0x0,%rax/ { fsbase = 1; next }
  fsbase && /lea +-0x[0-9a-f]+\(%rax\),%r[a-z0-9]+/ { held = $0; next }
  { fsbase = 0 }
  END { for (f in yield) print yield[f], "resume calls with a hoisted TLS address in frame:", f }' | sort
