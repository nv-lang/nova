#!/bin/sh
# С2 | conversions | d54-at-to-vs-d430-plain-to
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'Проверяемая форма для ЦЕЛЫХ — `@to_i8()…@to_uint()` (D430' spec/decisions/03-syntax.md
grep -nF -- '(300 as u32).to_u8() -> Result[u8, RangeError]' spec/decisions/04-effects.md
# C7 -- what the compiler says (nova 0.1.9 (release), собран из этого же дерева; std — NOVA_STD_PATH=<корень>/std).
# The package is stored as *.txt (a .nv in docs/ would be swept by the corpus tools).
# Copy this directory into the repository tree (the runtime is looked up from the cwd),
# drop the .txt suffixes, then from that directory:
#   export NOVA_STD_PATH=<repo>/std &&     nova build main.nv -o probe.exe && ./probe.exe
# seen 2026-11-30: plain form built: true
# the @-form (main-at.nv.txt, nova-at.toml.txt) seen 2026-11-30: error: main.nv:5:47: error: [E_STMT_SEP_MISSING] two statements on the same line must be separated by `;`
