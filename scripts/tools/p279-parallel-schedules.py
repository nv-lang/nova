#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""D71/D414. Run on Linux inside a targeted slot with a self-built Carina.

Only the scratch copies of emitted C get scheduling barriers. Keep the actual
scope driver, send, receive, cancellation, failure and endpoint cleanup paths.
A changed emission shape requires review. No probe may pass by failing to hook.
"""
import argparse
import os
from pathlib import Path
import re
import subprocess as sp
import tempfile

ROOT = Path(__file__).resolve().parents[2]
FIX = ROOT / "spec_tests/conformance/standalone/p279_parallel"
CG = ROOT / "compiler-codegen"
RT = "alloc_boehm effects fibers fiber_arena fiber_arena_win fiber_stats runtime driver typeid segv_diag net fs process eventloop"
CASES = {
    "pressure": ["reorder", "raw-before", "raw-full", "escalate"],
    "token": ["after", "full"],
    "late_timeout": ["after", "full"],
}


def instrument(c, name):
    def edit(pattern, rewrite):
        nonlocal c
        found = list(re.finditer(pattern, c))
        if len(found) != 1:
            raise RuntimeError(f"{name}: expected one {pattern!r}, found {len(found)}")
        m = found[0]
        c = c[:m.start()] + rewrite(m) + c[m.end():]

    def after(text, extra):
        edit(re.escape(text), lambda m: m[0] + "\n" + extra)

    after('#include "nova_rt/nova_rt.h"', '''
static nova_atomic_int pf_reads, pf_gate;
static Nova_ChannelState* pf_state;
static int pf_mode;
''')
    edit(r'Nova_ChannelPair (_novac_pair\d+) = nova_channel_new\([^\n]+;',
         lambda m: m[0] + f'''
    pf_state = {m[1]}.rx->state;
    nova_aint_init(&pf_reads, 0);
    nova_aint_init(&pf_gate, 0);
    pf_mode = atoi(getenv("PF_MODE"));
''')
    edit(r'    nova_runtime_drain_orphans\(\);', lambda m: r'''
    fprintf(stderr, "reads=%d writers=%d ", (int)nova_aint_load(&pf_reads),
            (int)nova_aint_load(&pf_state->writer_count));
''' + m[0])
    # Delay the real reader until the channel lock witnesses an actual waiter.
    after('if (_c->_pf_rx) {', r'''
    if (pf_mode == 2 || pf_mode == 3 || pf_mode == 4) {
        for (;;) {
            nova_park_mutex_lock(&pf_state->mu);
            int full = pf_state->count == pf_state->cap && pf_state->send_waiters != NULL;
            nova_park_mutex_unlock(&pf_state->mu);
            if (full) break;
            nova_fiber_yield();
        }
        fprintf(stderr, "full-waiter ");
        if (pf_mode == 4) NOVA_THROW("probe-full");
        if (pf_mode == 3) nova_scope_deliver_cancel(_c->_nova_base._nova_parent_scope, NULL);
        if (pf_mode == 2) {
            nova_aint_store(&pf_gate, 1);
            while (nova_aint_load(&pf_gate) == 1) nova_fiber_yield();
        }
    }
''')
    after("if (item.tag != NOVA_TAG_Option_Some) break;", "    nova_aint_inc(&pf_reads);")
    if name == "token":
        # The source calls token.cancel(). Delay that call, never replace it.
        edit(r'    \(void\)\(nova_fn_\w+cancel_token_request\(_novac_cap->token\)\);',
             lambda m: r'''
    while (pf_mode == 1 ? nova_aint_load(&pf_reads) < 2 : !nova_aint_load(&pf_gate))
        nova_fiber_yield();
    fprintf(stderr, "cancel-at=%d ", (int)nova_aint_load(&pf_reads));
''' + m[0] + "\n    nova_aint_store(&pf_gate, 2);")
    if name == "pressure":
        # Two raw queue injections are observations only. They do not model
        # cancellation of a surrounding token-bound Nova expression.
        edit(r'    nova_int _novac_l\d+ = \(\(nova_int\)64LL\);',
             lambda m: r'''
    if (pf_mode == 0) {
        fprintf(stderr, "before ");
        nova_scope_deliver_cancel(&_novac_q1, NULL);
    }
''' + m[0])
        edit(r'    \(void\)nova_chan_writer_send\(_c->_pf_tx, [^\n]+;',
             lambda m: '''
    if (pf_mode == 1 && value != 63)
        while (!nova_aint_load(&pf_reads)) nova_fiber_yield();
''' + m[0])
        after('_novac_supdone1: ;', r'''
    if (pf_mode == 1 && _novac_results1->len == 64)
        fprintf(stderr, "first=%ld ", (long)_novac_results1->data[0]);
''')
    return c


def check(binary, name, case, workers):
    mode = {"raw-before": 0, "reorder": 1, "after": 1, "full": 2, "raw-full": 3, "escalate": 4}[case]
    env = dict(os.environ, NOVA_MAXPROCS=str(workers), PF_MODE=str(mode))
    r = sp.run([binary], env=env, capture_output=True, text=True, timeout=12)
    out, err = r.stdout.strip(), r.stderr
    ok = r.returncode == 0 and "writers=0 " in err
    if mode >= 2:
        ok &= "full-waiter" in err
    if case == "escalate":
        ok = r.returncode == 101 and "full-waiter" in err and "probe-full" in err and not out
    elif case == "reorder":
        ok &= "first=63 " in err and "reads=64 " in err and out == "2016"
    elif case == "raw-before":
        ok &= "before " in err and "reads=0 " in err
    elif name == "token":
        at = re.search(r"cancel-at=(\d+)", err)
        ok &= out == "aborted" and bool(at and (int(at[1]) >= 2 if mode == 1 else int(at[1]) == 0))
    elif name == "late_timeout":
        reads = re.search(r"reads=(\d+)", err)
        ok &= out == "42" and bool(reads and (int(reads[1]) > 0 if mode == 1 else int(reads[1]) == 0))
    print(name, case, workers, r.returncode, out, err.strip(), flush=True)
    if not ok:
        raise RuntimeError(f"schedule failed: {name}/{case}/{workers}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("carina", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        for name, cases in CASES.items():
            src = FIX / (name + ".nv")
            c = sp.check_output([args.carina.resolve(), "emit", src], cwd=ROOT, text=True,
                                env=dict(os.environ, NOVAC_SELF_PATH=str(ROOT / "novac/src"),
                                         NOVA_STD_PATH=str(ROOT / "std/src")))
            count = re.search(r"nova-effect-count: (\d+)", c)
            if not count:
                raise RuntimeError(c[:500])
            path = Path(tmp) / (name + ".c")
            path.write_text(instrument(c, name))
            binary = path.with_suffix("")
            sp.run(["clang", "-O0", "-Wno-everything", "-ffunction-sections", "-fdata-sections",
                    "-Wl,--gc-sections", "-D_GNU_SOURCE", "-DNOVA_USE_LIBUV=1", "-DNOVA_GC_BOEHM",
                    "-DGC_THREADS", "-I", CG, "-I", "/usr/include/gc",
                    "-DNOVA_MAX_EFFECT_STORAGES=" + count[1], path,
                    *(CG / "nova_rt" / (f + ".c") for f in RT.split()),
                    "-luv", "-lgc", "-pthread", "-ldl", "-lrt", "-lm", "-o", binary], check=True)
            for case in cases:
                for workers in (1, 4):
                    check(binary, name, case, workers)


if __name__ == "__main__":
    main()
