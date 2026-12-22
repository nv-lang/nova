# SPDX-License-Identifier: MIT OR Apache-2.0
"""Exercise both native build drivers with deterministic subprocess results."""
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from carina_selfhost import build_linux
from carina_windows_steps import build_windows, BuildError


class FixedPoint(unittest.TestCase):
    def exercise(self, build, generations, smoke_error=False):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            work = root / "build"
            work.mkdir()
            seed = root / "seed"
            seed.write_bytes(b"seed")
            for name in ("novac/src/main.nv", "scripts/tools/carina-native-build.py"):
                path = root / name
                path.parent.mkdir(parents=True)
                path.touch()
            diag = root / "novac/src/diag/diag.nv"
            diag.parent.mkdir()
            diag.write_text("export fn ice(msg str, loc CallerLoc = caller_loc()) -> never { }\n")
            main = root / "novac/src/main.nv"
            main.write_bytes(b'// peer\r\nfn f() -> never => ice("main: failure")\r\n')
            values = iter(generations)
            emitters = []
            tested = []

            def emit(compiler):
                source = main
                if Path(compiler) == seed:
                    source = work / "seed-input/novac/src/main.nv"
                    self.assertIn(b'CallerLoc { file: "novac/src/main.nv", line: 2 }', source.read_bytes())
                else:
                    self.assertIn(b'ice("main: failure")', source.read_bytes())
                    self.assertIn("caller_loc()", diag.read_text())
                emitters.append(Path(compiler))
                return b"/* nova-effect-count: 13 */\n" + next(values)

            def runner(cmd, **kwargs):
                args = [str(x) for x in cmd]

                def arg(flag):
                    return Path(args[args.index(flag) + 1])

                self.assertEqual(kwargs["env"]["NOVA_MAXPROCS"], "2")
                self.assertFalse("NOVAC_UNIT" in kwargs["env"])
                if build == build_windows:
                    self.assertEqual(arg("--repo"), root)
                    if args[2] == "emit":
                        src = work / "seed-input/novac/src" if arg("--seed") == seed else Path("novac/src")
                        self.assertEqual(arg("--self-root"), src)
                        self.assertEqual(arg("--entry"), src / "main.nv")
                        arg("--out").write_bytes(emit(arg("--seed")))
                    elif args[2] == "link":
                        arg("--out").write_bytes(b"linked")
                    elif args[2] == "smoke":
                        tested.append(arg("--exe"))
                        if smoke_error:
                            return subprocess.CompletedProcess(cmd, 1)
                    else:
                        self.assertEqual(args[2], "libs")
                elif args[0] == "clang":
                    arg("-o").write_bytes(b"linked")
                elif args[0] == str(work / "hello"):
                    return subprocess.CompletedProcess(cmd, 0, b"wrong" if smoke_error
                                                       else b"carina-smoke-ok", b"")
                elif args[0] != "cmake":
                    self.assertEqual(args[1], "emit")
                    if args[2].endswith("hello.nv"):
                        tested.append(Path(args[0]))
                        kwargs["stdout"].write(b"/* nova-effect-count: 13 */\n")
                    else:
                        src = work / "seed-input/novac/src" if Path(args[0]) == seed else Path("novac/src")
                        self.assertEqual(Path(kwargs["env"]["NOVAC_SELF_PATH"]), src)
                        self.assertEqual(Path(args[2]), src / "main.nv")
                        kwargs["stdout"].write(emit(args[0]))
                return subprocess.CompletedProcess(cmd, 0)

            with patch.dict("os.environ", {"NOVAC_UNIT": "1"}, clear=True), patch("subprocess.run", runner):
                verified = build(root, seed, work)
            self.assertEqual(len(emitters), len(generations))
            self.assertEqual(len(set(emitters)), len(generations))
            self.assertEqual(verified, emitters[-1])
            self.assertEqual(tested, [verified])

    def test_convergence_and_failures(self):
        for build in (build_linux, build_windows):
            for values in ((b"a", b"a"), (b"a", b"b", b"b")):
                with self.subTest(driver=build.__name__, stages=len(values)):
                    self.exercise(build, values)
                    with self.assertRaises((BuildError, ValueError)):
                        self.exercise(build, values, smoke_error=True)
            with self.subTest(driver=build.__name__, drift=True):
                with self.assertRaisesRegex((BuildError, ValueError), "stage3|fixed point"):
                    self.exercise(build, (b"a", b"b", b"c"))


if __name__ == "__main__":
    unittest.main()
