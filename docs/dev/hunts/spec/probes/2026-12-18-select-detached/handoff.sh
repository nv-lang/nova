#!/bin/sh
set -eu
: "${TMPDIR:?use a scratch directory}"
for mode in dev release; do
    bin="$TMPDIR/select-detached-$mode"
    nova build spec_tests/conformance/standalone/spec_detached_example.nv --mode "$mode" --toolchain clang -o "$bin"
    for workers in 1 2 4; do
        for i in $(seq 1 10); do
            result=$(NOVA_MAXPROCS=$workers timeout 6 "$bin")
            echo "$mode $workers $i $result"
            test "$result" = 7
        done
    done
done
