#!/bin/sh
# С3 | stricteffects | oq-erased-refusal-still-open
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- '2. `E_EFFECT_ERASED_IN_FN_TYPE` — присвоение/передача/return fn-значения в' spec/open-questions.ru.md
grep -nF -- '`E_EFFECT_ERASED_IN_FN_TYPE` снят; реестр 221.1 №1917, №488' spec/decisions/04-effects.md
