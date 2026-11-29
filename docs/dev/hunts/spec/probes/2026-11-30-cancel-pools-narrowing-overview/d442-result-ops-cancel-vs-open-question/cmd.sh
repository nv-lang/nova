#!/bin/sh
# С5 | cancel | d442-result-ops-cancel-vs-open-question
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'исполняется — едино для прямого тела, `spawn` и Result-операций' spec/decisions/06-concurrency.md
grep -nF -- 'возвращают `Err`, и тело идёт до следующей точки приостановки' spec/decisions/06-concurrency.md
