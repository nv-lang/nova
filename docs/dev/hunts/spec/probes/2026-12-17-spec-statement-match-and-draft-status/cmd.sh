#!/usr/bin/env bash
# Пробы охоты трека spec 2026-12-17: утверждения шести глав (syntax, effects)
# о поведении компилятора против Oracle дерева $NOVA_REPO_ROOT.
# Для каждой пробы: копия <имя>.nv.txt во временный каталог, `nova check`,
# при успехе — `nova build` и запуск. Вывод печатается дословно.
set -uo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
NOVA="$ROOT/nova-cli/target/release/nova"
HERE="$(cd "$(dirname "$0")" && pwd)"
W="$(mktemp -d)"; trap 'rm -rf "$W"' EXIT
export NOVA_CACHE=0
cd "$ROOT"
"$NOVA" --version
for d in "$HERE"/*/; do
  p="$(basename "$d")"; [ -f "$d/$p.nv.txt" ] || continue
  cp "$d/$p.nv.txt" "$W/$p.nv"
  echo "===== $p: nova check"
  "$NOVA" check "$W/$p.nv" 2>&1 | cut -c1-400; echo "check exit ${PIPESTATUS[0]}"
  if "$NOVA" build "$W/$p.nv" --toolchain clang -o "$W/$p.bin" > "$W/$p.build" 2>&1; then
    echo "----- $p: built, run"
    timeout 20 "$W/$p.bin" 2>&1 | cut -c1-300; echo "run exit ${PIPESTATUS[0]}"
  else
    echo "----- $p: build failed"; grep -m3 -i 'error' "$W/$p.build" | cut -c1-300
  fi
done
