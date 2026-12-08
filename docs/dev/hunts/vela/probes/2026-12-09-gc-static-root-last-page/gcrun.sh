#!/usr/bin/env bash
# Как сняты метки «скан — публикация — развязка» на одном прогоне (отчёт
# 2026-12-09-gc-static-root-last-page.md). Всё — во временном каталоге:
#   1) исходники bdw-gc по тегу v8.2.6 — в $SCR/bdwgc;
#   2) libgc-gcdbg.patch поверх копии: журнал без замка stdio (писать в
#      stderr из остановленного мира нельзя — замок может держать
#      остановленный поток), метки старта чтения dirty-битов, цикла
#      soft_set_grungy_pages (GL: адрес и сырое слово pagemap), чистых
#      страниц последнего корня; свитчи NOVA_GCA (все статические корни
#      считать грязными) и NOVA_GCB (всю кучу считать грязной);
#   3) cmake-сборка libgc.so, носитель запускается с LD_LIBRARY_PATH на неё:
#      NOVA_GCDbg=2 NOVA_MAXPROCS=2 NOVA_GC_INCREMENTAL=1.
# В журнале носителя: «MUDbg publish» — публикация массива латча (зонд в
# nova_sched_pre_cancel_ensure дерева носителя), затем «dirty-read start»,
# строки GL последнего корня (17 строк на 18 страниц `_workers`) и
# «clean root page» с адресом поля указателя.
set -euo pipefail
SCR="${SCRATCH:?укажи временный каталог}"
HERE="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$SCR" && cd "$SCR"
[ -d bdwgc/.git ] || git clone -q --depth 1 --branch v8.2.6 https://github.com/ivmai/bdwgc.git bdwgc
rm -rf dbg && cp -a bdwgc dbg && rm -rf dbg/.git
( cd dbg && patch -p1 --forward < "$HERE/libgc-gcdbg.patch" )
cmake -S dbg -B dbgbuild -DCMAKE_BUILD_TYPE=Release -Dbuild_cord=OFF -Dbuild_tests=OFF \
      -Denable_docs=OFF -Denable_cplusplus=OFF -Denable_java_finalization=OFF \
      -Denable_gcj_support=OFF -Denable_throw_bad_alloc_library=OFF -Denable_large_config=ON \
      > cmake.log 2>&1
cmake --build dbgbuild -j8 --target gc > build.log 2>&1
echo "libgc: $SCR/dbgbuild/libgc.so.1"
