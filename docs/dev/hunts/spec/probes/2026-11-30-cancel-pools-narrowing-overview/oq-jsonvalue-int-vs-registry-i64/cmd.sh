#!/bin/sh
# С4 | json | oq-jsonvalue-int-vs-registry-i64
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- '`Int(int) | U64(u64) | F64(f64)` — варианты названы по типам Nova, как у `SqlValue`' spec/open-questions.ru.md
grep -nF -- 'три точных варианта `I64(i64)`, `U64(u64)`, `F64(f64)`' docs/plans/221.1-bug-sweep.md
