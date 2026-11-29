#!/bin/sh
# С6 | targetos | overview-en-target-os-rules-missing-in-ru
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'The explicit flag takes precedence over the environment variable.' spec/overview.md
grep -nF -- 'если флага нет, используется `NOVA_TARGET_OS`, затем ОС host. Этот выбор' spec/overview.ru.md
