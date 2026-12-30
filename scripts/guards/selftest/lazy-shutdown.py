# SPDX-License-Identifier: MIT OR Apache-2.0
"""Linux D92 and #2431 regression. Arguments: compiler, session scratch directory."""
import os
from pathlib import Path
import select
import shutil
import signal
import subprocess as sp
import sys
import tempfile
import time


def run(binary, mode, workers, sig, ignored=False, boundary=False):
    def ignore():
        signal.signal(sig, signal.SIG_IGN)

    with sp.Popen([binary, mode], bufsize=0, stdout=sp.PIPE, stderr=sp.PIPE,
                  env=dict(os.environ, NOVA_MAXPROCS=str(workers)),
                  preexec_fn=ignore if ignored else None) as p:
        def line(expected):
            if not select.select([p.stdout], [], [], 6)[0]:
                raise RuntimeError(("timeout", mode, workers, expected))
            actual = p.stdout.readline().strip()
            if actual != expected:
                raise RuntimeError((mode, workers, sig, expected, actual, p.poll()))

        try:
            if mode == "before":
                line(b"before")
                # #2431: interrupt the 400 ms sleep, without a detach task.
                time.sleep(0.08)
                p.send_signal(sig)
                out, err = p.communicate(timeout=4)
                expected = (0, b"unchanged\n", b"") if ignored else (-sig, b"", b"")
                assert (p.returncode, out, err) == expected, (sig, ignored, out, err, p.returncode)
                return
            if mode == "parallel":
                for _ in range(4):
                    line(b"child")
            else:
                if mode == "rollback":
                    line(b"retry")
                line(b"ready")
            if not boundary:
                p.send_signal(sig)
            if mode == "parallel":
                for _ in range(4):
                    line(b"done")
            line(b"INT" if sig == 2 else b"TERM")
            line(b"drain")
            p.send_signal(17 - sig)
            out, err = p.communicate(timeout=4)
            assert (p.returncode, out, err) == (0, b"finished\n", b""), (mode, out, err)
        finally:
            if p.poll() is None:
                p.kill()


def test(nova, scratch):
    root = Path(__file__).resolve().parents[3]
    src = scratch / "src"
    src.mkdir()
    fixture = root / "spec_tests/conformance/standalone/d92_lazy_shutdown.nv"
    (src / "main.nv").write_text(fixture.read_text().replace("module standalone.d92_lazy_shutdown", "module main"))
    (scratch / "nova.toml").write_text('[package]\nname = "probe"\nversion = "0.1.0"\n')
    binary = scratch / "probe"
    build = [nova, "build", "--toolchain", "clang", "src/main.nv", "-o", binary]
    sp.run(build, cwd=scratch, check=True, timeout=240)
    for workers in (1, 4):
        for sig in (2, 15):
            for ignored in (False, True):
                run(binary, "before", workers, sig, ignored)
            for mode in ("waiting", "drop", "parallel"):
                run(binary, mode, workers, sig)
    print("delivery and dispositions 20/20", flush=True)

    # Inject a signal in the actual two-syscall interval and an installation
    # failure. The old handler counts the replay. No global system changes.
    rt = scratch / "include/nova_rt"
    shutil.copytree(os.environ["NOVA_RT_DIR"], rt, ignore=shutil.ignore_patterns(".git", "build", "target"))
    path = rt / "eventloop.c"
    code = path.read_text()
    anchor = "    if (sigaction(SIGTERM, &sa, &saved_term)) {"
    assert code.count(anchor) == 1
    code = code.replace("static int lazy_activate(int* replay) {", """
static volatile sig_atomic_t seen;
static void record_int(int sig) { (void)sig; ++seen; }
__attribute__((constructor)) static void initial_int(void) {
    if (getenv("ROLLBACK_TEST")) signal(SIGINT, record_int);
}
static int lazy_activate(int* replay) {
    static int attempts;
    if (attempts++ && getenv("ROLLBACK_TEST") && seen != 1) abort();
""")
    path.write_text(code.replace(anchor, """
    if (attempts == 1) raise(getenv("GAP_TERM") ? SIGTERM : SIGINT);
    if ((attempts == 1 && getenv("ROLLBACK_TEST")) ||
        sigaction(SIGTERM, &sa, &saved_term)) {"""))
    env = dict(os.environ, NOVA_CACHE="0", NOVA_RT_DIR=str(rt), NOVA_CG_INCLUDE=str(rt.parent))
    # #2431: force an error in the actual main queue independently of
    # signal policy. Leave queue identity and error selection intact.
    header = rt / "fibers.h"
    body = header.read_text()
    site = '        nova_print_drained_error("nova: main scope error: ", nova_main_drain_error_str(q));'
    assert body.count(site) == 1
    header.write_text(body.replace(site, r"""
        if (getenv("TEST_MAIN_ERROR")) {
            q->first_error = "test error";
            q->first_error_message = nova_fiber_c_error_meta();
            q->first_error_kind = NOVA_THROW_USER;
        }
        if (getenv("TEST_MAIN_BYTES")) {
            static const char bytes[] = "test\0error-tail";
            nova_str message = {(const uint8_t*)bytes, sizeof("test\0error") - 1};
            q->first_error = bytes;
            q->first_error_message = nova_fiber_error_meta(message);
            q->first_error_kind = NOVA_THROW_USER;
        }
""" + site))
    sp.run(build, cwd=scratch, check=True, env=env, timeout=240)
    main_error = sp.run([binary], env=dict(env, TEST_MAIN_ERROR="1"),
                        capture_output=True, timeout=6)
    assert main_error.stderr == b"nova: main scope error: test error\n", main_error
    main_bytes = sp.run([binary], env=dict(env, TEST_MAIN_BYTES="1"),
                        capture_output=True, timeout=6)
    assert main_bytes.stderr == b"nova: main scope error: test\0error\n", main_bytes
    print("main queue diagnostic passed", flush=True)
    run(binary, "waiting", 4, 2, boundary=True)
    gap = sp.run([binary, "waiting"], env=dict(os.environ, GAP_TERM="1"), capture_output=True, timeout=5)
    assert gap.returncode == -15, gap
    os.environ["ROLLBACK_TEST"] = "1"
    run(binary, "rollback", 4, 15)
    print("interval INT captured, TERM still original, rollback and retry passed", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir=sys.argv[2]) as tmp:
        test(Path(sys.argv[1]).resolve(), Path(tmp))
