#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Linux, glibc gettid. Run in a targeted slot with a freshly built Oracle.
set -euo pipefail
ulimit -c 0
nova=${1:?pass the Oracle executable}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$(dirname "$0")/../.."
src=spec_tests/conformance/standalone

# Instrument copies so the portable conformance tests need no Linux ABI.
sed -e 's/module standalone.p279_os_thread/module probe/' \
    -e '/^import std.time.duration/a extern "C" fn gettid() -> i32' \
    -e '/^fn leaf(x int)/a\    ro tid = gettid()' \
    -e '/^    2.to_millis().sleep()/a\    if tid != gettid() { panic("owner moved") }' \
    -e '/^fn main()/a\    ro parent = gettid()\n    ro a = identify()\n    ro b = identify()\n    if a == parent || b == parent || a == b || gettid() != parent { panic("wrong entry") }' \
    "$src/p279_os_thread.nv" >"$work/probe.nv"
cat >>"$work/probe.nv" <<'NV'

#os_thread
fn identify() -> i32 => gettid()
NV
sed -e 's/module standalone.p279_oscancel/module cancel/' \
    -e '/^import std.time.duration/a extern "C" fn gettid() -> i32' \
    -e '/^fn wait_here()/a\    ro tid = gettid()' \
    -e '/^    defer {/a\        if tid != gettid() { panic("cleanup moved") }' \
    "$src/p279_oscancel.nv" >"$work/cancel.nv"
# Remove only the final identity entry's attribute.
sed 's/module probe/module mutant/' "$work/probe.nv" | \
    sed '/^#os_thread$/{N;s/^#os_thread\nfn identify()/fn identify()/;}' >"$work/mutant.nv"
for name in probe cancel mutant; do
    "$nova" build --strict-effects "$work/$name.nv" -o "$work/$name"
done
for workers in 1 4; do
    export NOVA_MAXPROCS=$workers
    echo "Dedicated owner checks on $workers worker(s)"
    [[ $(timeout -k 2 10 "$work/probe") == 42 ]]
    [[ $(timeout -k 2 10 "$work/cancel") == $'cleanup\ncleanup\njoined' ]]
    if timeout -k 2 10 "$work/mutant" >"$work/log" 2>&1; then exit 1; fi
    grep -q 'panic: wrong entry' "$work/log"
done
