#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
set -eu
python3 - <<'PY'
from pathlib import Path

path = Path("novac/src/check/qualified.nv")
lines = path.read_text(encoding="utf-8").splitlines()

def fragment(name, end):
    start, = [i for i, line in enumerate(lines) if line.startswith("fn Checker mut @" + name + "(")]
    first = lines.index("    for m in @ctx.fns.relative {", start, lines.index("}", start))
    last = lines.index("    }", first) + 1
    print(f"{path}:{first+1}-{last}")
    print(*lines[first:last], sep="\n")
    if [line.strip() for line in lines[first:last]] != end.strip().splitlines():
        raise SystemExit("source changed: inspect " + name)

# Pin the complete loops. A shared resolver or a second-home check invalidates
# this witness even if the old diagnostics still occur elsewhere in the file.
fragment("qualified_call", """
for m in @ctx.fns.relative {
if m.qualifier != prefix { continue }
if home != "" && home != m.home {
@reject_first_leaf_of(kids, "ambiguous relative module qualifier (D29)")
return true
}
home = m.home
}
""")
fragment("qualified_value", """
for m in @ctx.fns.relative {
if m.qualifier != prefix { continue }
if !@function_value(e, leaf_text(kids[2]), m.home) {
@reject_first_leaf_of(kids, "expected a unique exported function value in the imported module (D29)")
}
return true
}
""")
PY
