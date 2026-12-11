#!/usr/bin/env bash
# Проба «trace-walk» (eventloop.c, process.c): трасса хэндла неудачного спавна до обхода на выходе
# Копирует рантайм в скретч $1, вносит в КОПИЮ три отпечатка (неудачный спавн,
# после освобождения, каждый хэндл обхода), собирает носитель вручную и гонит
# его один раз. На дереве до правки: обход встречает адрес освобождённого
# запроса с type=0 flags=0, затем `uv_close: Assertion '0' failed`.
# Нужен compiler-codegen/target/debug/nova-codegen и собранный libuv.a.
set -euo pipefail
ROOT="${NOVA_REPO_ROOT:?укажи корень репозитория}"
W="${1:?укажи рабочий каталог скретча}"; mkdir -p "$W"; W="$(cd "$W" && pwd)"
FIX="$ROOT/spec_tests/conformance/standalone/process_spawn_fail_handle_leaves_loop.nv"
CF=(-O1 -g -w -Wno-everything -fPIC -fno-omit-frame-pointer -D_GNU_SOURCE
    -DNOVA_USE_LIBUV=1 -DNOVA_GC_BOEHM -DGC_THREADS)
# копия рантайма; сабмодули — ссылками
rm -rf "$W/rt"; mkdir -p "$W/rt"; cp "$ROOT"/compiler-codegen/nova_rt/*.[ch] "$W/rt/"
for m in libuv gc libatomic_ops; do ln -s "$ROOT/compiler-codegen/nova_rt/$m" "$W/rt/$m"; done
python3 - "$W/rt" <<'PY'
import sys
d = sys.argv[1]
p = d + '/eventloop.c'; s = open(p).read()
a = "    (void)arg;\n    if (!uv_is_closing(handle)) {"
assert a in s
s = s.replace(a, '    (void)arg;\n    fprintf(stderr, "X1 walk h=%p type=%d flags=%x\\n", (void*)handle, (int)handle->type, (unsigned)handle->flags);\n    if (!uv_is_closing(handle)) {')
open(p, 'w').write(s)
p = d + '/process.c'; s = open(p).read()
a = "        _proc_release(req);\n        return (nova_int)rc;"
assert a in s, "spawn-failure path not found (tree already fixed?)"
s = s.replace(a, '        if (req->proc.pid == 0) fprintf(stderr, "X1 spawn-fail req=%p flags=%x pid=%d\\n", (void*)req, (unsigned)req->proc.flags, (int)req->proc.pid);\n' + a)
open(p, 'w').write(s)
PY
mkdir -p "$W/generated"
NOVA_CACHE=0 NOVA_MULTI_TU=0 "$ROOT/compiler-codegen/target/debug/nova-codegen" test-build "$FIX" \
    --toolchain clang --tmp-dir "$W/generated" --keep-artifacts >/dev/null 2>&1
cp "$W"/generated/*.c "$W/main.c"
LIBUV_A="$(find "$ROOT/target/libuv-cache" -name libuv.a -printf '%T@ %p\n' | sort -nr | sed -n '1s/^[^ ]* //p')"
for f in alloc_boehm driver effects eventloop fiber_arena fiber_stats fibers fs net process runtime segv_diag typeid; do
    clang -c "$W/rt/$f.c" -o "$W/$f.o" "${CF[@]}" -I"$W/rt/libuv/include" -I"$W/rt/gc/include" &
done; wait
clang -c "$W/main.c" -o "$W/main.o" "${CF[@]}" -I"$ROOT/compiler-codegen" -I"$W/rt/libuv/include"
printf 'volatile int _nova_bench_heap_sampler_stop = 0;\nunsigned long _nova_bench_heap_sample_interval_ns = 0;\n' > "$W/benchdef.c"
clang -c "$W/benchdef.c" -o "$W/benchdef.o" "${CF[@]}"
clang -o "$W/x1" "$W"/*.o "$LIBUV_A" -lgc -lpthread -ldl -lm
set +e
(cd "$W" && ulimit -c 0; NOVA_GC_INCREMENTAL=0 timeout 60 ./x1 2>&1 | grep -E 'X1|^Assertion|x1:')
echo "код выхода программы: ${PIPESTATUS[0]}"
