#!/bin/sh
# С3 | newtype | conversions-row-self-ctor-vs-d52
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'ro g Row = Row(d)              // ERROR E_NEWTYPE_CTOR_SELF' spec/conversions.ru.md
grep -nF -- 'принимает `W(e)` при `e W` как тождество — реестр 221.1 №1596' spec/decisions/02-types.md
# C7 -- what the compiler says (nova 0.1.9 (release), собран из этого же дерева; std — NOVA_STD_PATH=<корень>/std).
# The package is stored as *.txt (a .nv in docs/ would be swept by the corpus tools).
# Copy this directory into the repository tree (the runtime is looked up from the cwd),
# drop the .txt suffixes, then from that directory:
#   export NOVA_STD_PATH=<repo>/std &&     nova build main.nv -o probe.exe && ./probe.exe
# seen 2026-11-30: 100
