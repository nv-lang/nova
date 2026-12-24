#!/usr/bin/env bash
set -eu
src=$(cd "$(dirname "$0")" && pwd)
: "${PROBE_DIR:?Set PROBE_DIR to a fresh absolute scratch directory}"
mkdir "$PROBE_DIR"
for name in ordinary timed reader boolean block unspent; do
    dest="$PROBE_DIR/$name/probe"
    mkdir -p "$dest"
    cp "$src/nova.toml.txt" "$dest/nova.toml"
    cp "$src/$name.nv.txt" "$dest/attempt.nv"
    test -s "$dest/attempt.nv"
    (
        cd "$dest"
        rc=0
        nova build --toolchain clang attempt.nv -o "$dest/app" >build.log 2>&1 || rc=$?
        test -s build.log || test -x app
        echo "$name build $rc"
        cat build.log
        if [ "$rc" = 0 ]; then
            test -x app
            timeout 10 ./app
            echo "$name run 0"
        fi
    )
done
