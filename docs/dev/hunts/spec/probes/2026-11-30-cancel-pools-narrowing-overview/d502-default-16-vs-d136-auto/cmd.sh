#!/bin/sh
# С2 | pools | d502-default-16-vs-d136-auto
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'Число воркеров по умолчанию (16) и предельное число блокирующих потоков' spec/decisions/06-concurrency.md
grep -nF -- 'ENV NOVA_MAXPROCS  >  uv_available_parallelism()' spec/decisions/06-concurrency.md
# C7 -- what the compiler says (nova 0.1.9 (release), собран из этого же дерева; std — NOVA_STD_PATH=<корень>/std).
# The package is stored as *.txt (a .nv in docs/ would be swept by the corpus tools).
# Copy this directory into the repository tree (the runtime is looked up from the cwd),
# drop the .txt suffixes, then from that directory:
#   export NOVA_STD_PATH=<repo>/std &&     nova build main.nv -o probe.exe && ./probe.exe
# seen 2026-11-30: maxprocs=20 workers=20 (машина: 20 логических ядер)
