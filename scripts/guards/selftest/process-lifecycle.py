# SPDX-License-Identifier: MIT OR Apache-2.0
"""Linux end-to-end checks for D92/D492. Pass the built CLI and a session scratchpad.

Use NOVA_LIFECYCLE_PROOFS=1 to inject an expiry and two mutations into
private runtime copies. Set NOVA_STD_PATH, NOVA_RT_DIR and NOVA_CG_INCLUDE
to the checkout under test when the CLI is outside that checkout.
"""
import os
from pathlib import Path
import resource
import select
import signal
import shutil
import subprocess as sp
import sys
import tempfile


def limited():
    resource.setrlimit(resource.RLIMIT_NOFILE, (40, 40))


def expect(binary, cwd, args, expected):
    run = sp.run([binary, *args], cwd=cwd, capture_output=True, timeout=15,
                 # Bound event-loop descriptors independently of host CPU count.
                 env=dict(os.environ, NOVA_MAXPROCS="1"),
                 preexec_fn=limited, input=b"parent input\n")
    if run.returncode or run.stdout != expected:
        raise RuntimeError((args, run.returncode, run.stdout, run.stderr))


def signals(binary, cwd, mode, workers, first):
    with sp.Popen(["stdbuf", "-oL", binary, mode], cwd=cwd, stdout=sp.PIPE,
                  stderr=sp.PIPE, env=dict(os.environ, NOVA_MAXPROCS=str(workers))) as p:
        try:
            for marker, sig in [(b"ready\n", first), (b"draining\n", 17 - first)]:
                if not select.select([p.stdout], [], [], 5)[0] or p.stdout.readline() != marker:
                    raise RuntimeError((mode, workers, marker, p.poll()))
                p.send_signal(sig)
            out, err = p.communicate(timeout=5)
            if p.returncode or out != f"{first}\n".encode() or err:
                raise RuntimeError((mode, workers, first, out, err))
        finally:
            if p.poll() is None:
                p.kill()


def runtime_proofs(build, binary, scratch):
    """Instrument isolated copies, including an actual expiry inside synchronous spawn."""
    cg = scratch / "compiler-codegen"
    rt = cg / "nova_rt"
    original = Path(os.environ.get("NOVA_RT_DIR", root / "compiler-codegen/nova_rt"))
    shutil.copytree(original, rt, ignore=shutil.ignore_patterns(".git", "build", "target"))
    env = dict(os.environ, NOVA_RT_DIR=str(rt), NOVA_CG_INCLUDE=str(cg), NOVA_CACHE="0")

    def instrument(name, replacements):
        path = rt / name
        source = path.read_text()
        changed = source
        for anchor, replacement in replacements:
            if changed.count(anchor) != 1:
                raise RuntimeError(("stale anchor", name, anchor))
            changed = changed.replace(anchor, replacement)
        path.write_text(changed)
        try:
            sp.run(build, cwd=scratch, check=True, timeout=300, env=env)
        finally:
            path.write_text(source)

    # Refuse submission before libuv owns the fd. Repeated rejected and
    # consumed inputs exhaust the 40-fd budget if cleanup loses ownership.
    submit = "uv_fs_close(nova_current_loop(), &fr->req, (uv_file)fd, _fs_cb)"
    release = "if (fd >= 3) (void)fs_close(fd);"
    instrument("fs.c", [
        (submit, "UV_ENOMEM"),
        (release, release + """
    if (fd >= 3 && (fcntl(fd, F_GETFD) != -1 || errno != EBADF)) {
        fprintf(stderr, "stdin fd still open: %d\\n", (int)fd);
        abort();
    }"""),
    ])
    (scratch / "new").write_bytes(b"xy\n")
    shutil.copyfile(scratch / "payload", scratch / "before")
    expect(binary, scratch, ["files"], b"3145728\n3\nfiles ok\n")
    print("close submission refusal passed", flush=True)

    anchor = "    /* Last cancellation check before publishing the owner."
    reap = "        _pc_kill(c);\n        proc_child_release(c);"
    instrument("process.c", [
        (anchor, "    if (cancel) { uv_sleep(450); uv_run(loop, UV_RUN_NOWAIT); }\n" + anchor),
        (reap, '        fprintf(stderr, "intercepted=%d\\n", (int)c->pid);\n' + reap),
    ])
    ran = sp.run([binary, "cancel"], cwd=scratch, capture_output=True, timeout=6, check=True)
    if ran.stdout != b"cancel ok\n" or not ran.stderr.startswith(b"intercepted="):
        raise RuntimeError((ran.stdout, ran.stderr))
    pid = int(ran.stderr.split(b"=")[1])
    if Path(f"/proc/{pid}").exists():
        raise RuntimeError("unpublished child survived cancellation")
    print("expiry before Child delivery passed", flush=True)

    instrument("fs.c", [("O_CLOEXEC | (no_follow_final ? O_NOFOLLOW : 0) | O_NONBLOCK | O_NOCTTY",
                         "O_CLOEXEC | O_NONBLOCK | O_NOCTTY")])
    (scratch / "new").write_bytes(b"xy\n")
    shutil.copyfile(scratch / "payload", scratch / "before")
    ran = sp.run(["stdbuf", "-oL", binary, "files"], cwd=scratch, capture_output=True, timeout=15)
    if not ran.returncode or ran.stdout.count(b"3145728\n") != 2:
        raise RuntimeError(("symlink mutation was not observed", ran.stdout, ran.stderr))
    print("symlink mutant detected", flush=True)

    instrument("eventloop.c", [("if (nova_aint_cas(&shutdown_reason, &empty, sig)) {",
                               "(void)empty; nova_aint_store(&shutdown_reason, sig); {")])
    try:
        signals(binary, scratch, "listen", 1, 2)
    except RuntimeError as err:
        if "lost INT" not in str(err):
            raise
    else:
        raise RuntimeError("last-signal-wins mutant escaped")
    print("signal overwrite mutant detected", flush=True)
    instrument("eventloop.c", [("w = shutdown_waiters; w; w = w->next",
                                "w = shutdown_waiters; w; w = NULL")])
    try:
        signals(binary, scratch, "multi", 4, 15)
    except RuntimeError as err:
        if err.args[0] != ("multi", 4, b"draining\n", None):
            raise
    else:
        raise RuntimeError("single-wakeup mutant escaped")
    print("single-wakeup mutant detected", flush=True)
    # Make stale registrations observable independently of process RSS.
    anchor = "        Subscription** at = &subscriptions;"
    instrument("eventloop.c", [
        (anchor, "        GC_gcollect();\n" + anchor),
        ("        s->next = subscriptions;", """        unsigned count = 0;
        for (Subscription* p = subscriptions; p; p = p->next) ++count;
        if (count > 32) abort();
        s->next = subscriptions;"""),
    ])
    signals(binary, scratch, "token", 1, 2)
    print("weak subscription sweep passed", flush=True)
    instrument("eventloop.c", [("if (sig) deliver_token(token, sig);",
                                "if (sig) (void)token;")])
    try:
        signals(binary, scratch, "early", 1, 2)
    except RuntimeError as err:
        if err.args[0][:3] != ("early", 1, b"draining\n"):
            raise
    else:
        raise RuntimeError("late subscription mutant escaped")
    print("late subscription mutant detected", flush=True)
    sp.run(build, cwd=scratch, check=True, timeout=300, env=env)
    signals(binary, scratch, "listen", 1, 2)
    signals(binary, scratch, "multi", 4, 15)
    (scratch / "new").write_bytes(b"xy\n")
    shutil.copyfile(scratch / "payload", scratch / "before")
    expect(binary, scratch, ["files"], b"3145728\n3\nfiles ok\n")
    signals(binary, scratch, "early", 1, 2)
    signals(binary, scratch, "token", 4, 15)
    print("restored runtime passed", flush=True)


def run(nova, source, scratch):
    # Keep the parent component in module standalone.process_lifecycle (D78).
    src = scratch / "src" / "standalone"
    src.mkdir(parents=True)
    f = src / source.name
    manifest = scratch / "nova.toml"
    binary = scratch / "service"
    manifest.write_text('[package]\nname = "standalone"\nversion = "0.1.0"\n')
    code = source.read_text()
    take = "            consume returned = rejected.into_file()"
    if take not in code:
        raise RuntimeError("missing rejected file recovery")
    f.write_text(code.replace(take, take + "\n            consume again = rejected.into_file()\n            again.close()?", 1))
    result = sp.run([nova, "check", f], cwd=scratch, capture_output=True, timeout=90)
    if result.returncode != 1 or b"D131" not in result.stderr + result.stdout:
        raise RuntimeError(("reused rejection", result.stdout, result.stderr))
    for old, new, marker in [
        ("    if replace {", "    ro _ = ports.stdin(input)\n    if replace {", "D131"),
        ("    child.wait()\n}\n\nfn duplicate", "    ro _ = cmd.start_with(ports)\n    child.wait()\n}\n\nfn duplicate", "D131"),
        ("    if replace {", "    ro _ = input.close()\n    if replace {", "D131"),
    ]:
        if code.count(old) != 1:
            raise RuntimeError(old)
        f.write_text(code.replace(old, new))
        result = sp.run([nova, "check", f], cwd=scratch, capture_output=True, timeout=90)
        if result.returncode != 1 or marker.encode() not in result.stderr + result.stdout:
            raise RuntimeError((old, result.stdout, result.stderr))
    print("ownership negatives 4/4", flush=True)
    f.write_text(code)
    build = [nova, "build", "--toolchain", "clang", f, "-o", binary]
    sp.run(build, cwd=scratch, check=True, timeout=300)
    expect(binary, scratch, ["listen"], b"ready\nunsupported\n")
    for workers in (1, 4):
        for sig in (signal.SIGINT, signal.SIGTERM):
            signals(binary, scratch, "token", workers, int(sig))
    print("lazy tokens 4/4", flush=True)
    expect(binary, scratch, ["local"], b"local ok\n")
    manifest.write_text(manifest.read_text() + '\n[runtime]\nshutdown = "managed"\n')
    sp.run(build, cwd=scratch, check=True, timeout=300)
    expect(binary, scratch, [], b"lifecycle ok\n")
    for name in ("before", "payload"):
        with (scratch / name).open("wb") as stream:
            stream.truncate(3 * 1024 * 1024)
    (scratch / "new").write_bytes(b"xy\n")
    (scratch / "link").symlink_to("payload")
    os.mkfifo(scratch / "fifo")
    (scratch / "cursor").write_bytes(b"abcdef\n")
    expect(binary, scratch, ["cursor"], b"def\ncursor ok\n")
    collision = sp.run(["/bin/sh", "-c", 'exec 4<cursor; exec "$1" collision', "sh", binary],
                       cwd=scratch, capture_output=True, timeout=10)
    if collision.returncode or collision.stdout != b"collision ok\n":
        raise RuntimeError(("descriptor collision", collision))
    print("cursor and virtual fd collision passed", flush=True)
    expect(binary, scratch, ["files"], b"3145728\n3\nfiles ok\n")
    expect(binary, scratch, ["cancel"], b"cancel ok\n")
    pid = int((scratch / "child.pid").read_text())
    if Path(f"/proc/{pid}").exists():
        raise RuntimeError("child survived its owner")
    print("files, 40-fd limit, cancellation and reaping passed", flush=True)
    for workers in (1, 4):
        for mode in ("listen", "early", "retry", "multi", "token"):
            for sig in (signal.SIGINT, signal.SIGTERM):
                signals(binary, scratch, mode, workers, int(sig))
    print("signals 20/20", flush=True)
    if os.environ.get("NOVA_LIFECYCLE_PROOFS") == "1":
        runtime_proofs(build, binary, scratch)
    expect(binary, scratch, ["prebound"], b"prebound ok\n")


if __name__ == "__main__":
    if not sys.platform.startswith("linux") or len(sys.argv) != 3:
        sys.exit("Linux: python3 process-lifecycle.py <nova> <session-scratchpad>")
    root = Path(__file__).resolve().parents[3]
    with tempfile.TemporaryDirectory(dir=sys.argv[2]) as work:
        run(Path(sys.argv[1]).resolve(),
            root / "spec_tests/conformance/standalone/process_lifecycle.nv", Path(work))
