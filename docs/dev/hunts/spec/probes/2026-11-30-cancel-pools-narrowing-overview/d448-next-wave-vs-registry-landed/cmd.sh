#!/bin/sh
# С4 | stricteffects | d448-next-wave-vs-registry-landed
# Run from the repository root: both places print, with their line numbers.
# A missing line is itself the news -- the place moved or was fixed.
grep -nF -- 'переписывание фикстуры — следующей волной; №488 закрывается после исправления' spec/decisions/04-effects.md
grep -nF -- 'проход удалён (−467 строк), остался `strict_effects_enabled()`' docs/plans/221.1-bug-sweep.md
