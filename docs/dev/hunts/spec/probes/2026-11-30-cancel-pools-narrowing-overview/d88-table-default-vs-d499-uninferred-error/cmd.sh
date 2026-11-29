#!/bin/sh
# С5 | generics | d88-table-default-vs-d499-uninferred-error
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'Аргументов нет / `T` не выводится / нет явной аннотации | Используется default' spec/decisions/03-syntax.md
grep -nF -- 'default применяется, только когда аргумент не' spec/decisions/03-syntax.md
# C7 -- what the compiler says (nova 0.1.9 (release), собран из этого же дерева; std — NOVA_STD_PATH=<корень>/std).
# The package is stored as *.txt (a .nv in docs/ would be swept by the corpus tools).
# Copy this directory into the repository tree (the runtime is looked up from the cwd),
# drop the .txt suffixes, then from that directory:
#   export NOVA_STD_PATH=<repo>/std &&     nova build main.nv -o probe.exe && ./probe.exe
# seen 2026-11-30: built ok: 0
