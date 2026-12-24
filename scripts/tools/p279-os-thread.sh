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

#thread(new)
fn identify() -> i32 => gettid()
NV
sed -e 's/module standalone.p279_oscancel/module cancel/' \
    -e '/^import std.time.duration/a extern "C" fn gettid() -> i32' \
    -e '/^fn wait_here()/a\    ro tid = gettid()' \
    -e '/^    defer {/a\        if tid != gettid() { panic("cleanup moved") }' \
    "$src/p279_oscancel.nv" >"$work/cancel.nv"
# Remove only the final identity entry's attribute.
sed 's/module probe/module mutant/' "$work/probe.nv" | \
    sed '/^#thread(new)$/{N;s/^#thread(new)\nfn identify()/fn identify()/;}' >"$work/mutant.nv"
for name in probe cancel mutant; do
    "$nova" build --strict-effects "$work/$name.nv" -o "$work/$name"
done
run_owner_case() {
    local name=$1 rc=0
    timeout -k 2 10 "$work/$name" >"$work/log" 2>&1 || rc=$?
    case $rc in
        124|137|143)
            echo "$name ($NOVA_MAXPROCS workers) timed out after 10s, no verdict" >&2
            exit 124 ;;
    esac
    if [[ $name == mutant ]]; then
        if (( rc != 0 )) && grep -q 'panic: wrong entry' "$work/log"; then return 0; fi
    elif (( rc == 0 )) && [[ $(<"$work/log") == "$2" ]]; then
        return 0
    fi
    echo "$name ($NOVA_MAXPROCS workers) failed with status $rc" >&2
    cat "$work/log" >&2
    exit 1
}
for workers in 1 4; do
    export NOVA_MAXPROCS=$workers
    echo "Dedicated owner checks on $workers worker(s)"
    run_owner_case probe 42
    run_owner_case cancel $'cleanup\ncleanup\njoined'
    run_owner_case mutant
done
