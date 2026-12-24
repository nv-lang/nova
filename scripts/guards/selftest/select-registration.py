# SPDX-License-Identifier: MIT OR Apache-2.0
"""Interrupt select registration on either side of queue insertion (#2619).

Use the checked-out std and runtime, instrumenting only private copies. The
normal fixture cancels after both arms are waiting. Here the registering
fiber requests cancellation from its spawn parent and hits a real safepoint
while still holding the channel lock. Cancelling the worker's bookkeeping
scope would also cancel unrelated fibers and invalidate the test.
"""
import os
from pathlib import Path
import resource
import shutil
import subprocess as sp
import sys
import tempfile


HOOK = r"""
static inline nova_int nv_test_select_registration(nova_int point) {
    const char* chosen = getenv("NOVA_TEST_REGISTRATION");
    if (!chosen || chosen[0] != '0' + point || chosen[1]) return 0;
    mco_coro* co = mco_running();
    NovaSpawnCtxBase* ctx = co ? (NovaSpawnCtxBase*)mco_get_user_data(co) : NULL;
    NovaFiberQueue* owner = ctx ? ctx->_nova_parent_scope : NULL;
    if (!owner || !_nova_preempt_ptr) abort();
    if (nova_abool_load(&owner->cancel_requested)) return 0;
    nova_scope_deliver_cancel(owner, NULL);
    fprintf(stderr, "interrupt %d\n", (int)point);
    __atomic_store_n(_nova_preempt_ptr, 1, __ATOMIC_RELAXED);
    nova_preempt_check();
    return 1;
}

"""


def instrument(channel, header):
    anchor = "static inline nova_unit nova_select_receive_close_if_open("
    source = header.read_text(encoding="utf-8")
    if source.count(anchor) != 1:
        raise RuntimeError("missing select runtime anchor")
    header.write_text(source.replace(anchor, HOOK + anchor), encoding="utf-8")

    lines = channel.read_text(encoding="utf-8").splitlines(keepends=True)
    declaration = 'extern "C" fn nvchan_catalogue_link('
    points = ("ro _ = unsafe { nvchan_catalogue_link(",
              "ch.recv_waiters.push(SelectRecv {",
              "ro _ = unsafe { nvchan_catalogue_link_send(",
              "ch.send_waiters.push(SelectSend {")
    for point, key in enumerate(points, 1):
        index, = (i for i, line in enumerate(lines) if line.lstrip().startswith(key))
        lines.insert(index + 1, f"        ro _ = nv_test_select_registration({point})\n")
    index, = (i for i, line in enumerate(lines) if line.startswith(declaration))
    lines.insert(index, 'extern "C" fn nv_test_select_registration(point int) -> int\n')
    channel.write_text("".join(lines), encoding="utf-8")


def run(nova, root, work):
    std = work / "std" / "src"
    rt = work / "compiler-codegen" / "nova_rt"
    shutil.copytree(root / "std" / "src", std)
    shutil.copytree(root / "compiler-codegen" / "nova_rt", rt)
    instrument(std / "concurrency/nvchan.nv", rt / "channels.h")
    project = work / "fixture"
    project.mkdir()
    (project / "nova.toml").write_text('[package]\nname = "standalone"\nversion = "0.1.0"\n')
    source = root / "spec_tests/conformance/standalone/nvchan_select_cancel_link.nv"
    shutil.copyfile(source, project / source.name)
    env = dict(os.environ, NOVA_STD_PATH=str(std), NOVA_RT_DIR=str(rt),
               NOVA_CG_INCLUDE=str(rt.parent))
    binary = project / "app"
    sp.run([nova, "build", "--toolchain", "clang", source.name, "-o", binary],
           cwd=project, env=env, check=True, timeout=300)
    failures = []
    for point in range(1, 5):
        for workers in (1, 4):
            case = f"point {point}, workers {workers}"
            try:
                result = sp.run([binary], cwd=project, capture_output=True, timeout=12,
                                env=dict(env, NOVA_TEST_REGISTRATION=str(point),
                                         NOVA_MAXPROCS=str(workers)))
            except sp.TimeoutExpired:
                failures.append(f"{case} timed out")
                continue
            if (result.returncode or result.stdout != b"registration cancelled"
                    or result.stderr.splitlines().count(f"interrupt {point}".encode()) != 1):
                failures.append(f"{case} exit {result.returncode} "
                                f"{result.stdout!r} {result.stderr!r}")
    if failures:
        sys.exit("\n".join(failures))
    print("select registration cancellation 8/8")


if __name__ == "__main__":
    if not sys.platform.startswith("linux") or len(sys.argv) != 3:
        sys.exit("Linux: python3 select-registration.py <nova> <session-scratchpad>")
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    with tempfile.TemporaryDirectory(dir=sys.argv[2]) as directory:
        run(Path(sys.argv[1]).resolve(), Path(__file__).resolve().parents[3], Path(directory))
