#!/bin/sh
# С5 | conversions | d430-try-prefix-vs-renamed
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'Имя: приставка `try_` = проверяемая версия' spec/decisions/04-effects.md
grep -nF -- 'фаллибельные, все без `try_`' spec/decisions/04-effects.md
