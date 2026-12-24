#!/usr/bin/env bash
# Проба охоты трека spec 2026-12-17: статус D184 против записей плана 114.
# Цитаты ищутся дословно из корня репозитория; пропавшая строка — сама
# новость (место поправлено или переехало).
#  А — строка статуса D184 в каноне (с 2026-05-31 не менялась);
#  Б — план 114 требует поднять D184 из draft в active в Ф.8.1;
#  В — итог плана перечисляет Ф.8.2 и не перечисляет Ф.8.1;
#  Г — глава ссылается на блок как на действующую норму.
# Замечание: правки тела D184 (амендмент плана 148, переработанный D33) не
# являются доказательством финализации самого D184 — они про другое.
set -uo pipefail
cd "${NOVA_REPO_ROOT:?укажи корень репозитория}"
echo "--- А. статус D184:";   grep -nF -- '> **Статус:** 🆕 draft (Plan 114 Ф.0; финализируется в Ф.8).' spec/decisions/03-syntax.md
echo "--- Б. план 114, Ф.8:"; grep -nF -- '**Ф.8.1** Промоутить D184 draft из Ф.0.1 в active.' docs/plans/114-keyword-refresh-ro-mut-no-let.md
echo "--- В. итог плана 114:"; grep -nF -- '> **Status:** 🟢 CLOSED for ship — Ф.0 + Ф.1 (parser core + Ф.1.5 hard-cutover) +' docs/plans/114-keyword-refresh-ro-mut-no-let.md
grep -nF -- '> Ф.5/Ф.6 (bulk corpus + markdown rewrite ~12K sites) + Ф.8.2 (spec amendments)' docs/plans/114-keyword-refresh-ro-mut-no-let.md
echo "--- Г. глава:";          grep -nF -- '[D184](decisions/03-syntax.md#current-d184)' spec/modules.md
