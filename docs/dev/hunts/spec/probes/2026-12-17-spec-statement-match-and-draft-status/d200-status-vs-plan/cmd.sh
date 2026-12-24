#!/usr/bin/env bash
# Проба охоты трека spec 2026-12-17: статус D200 против записей планов
# 114.4 / 114.4.1. Цитаты ищутся дословно из корня репозитория.
#  А — строка статуса D200 в каноне;
#  Б — тело блока: РЕАЛИЗАЦИЯ (парсер), 2026-07-24 — не утверждение нормы;
#  В — план 114.4.1 назначает «D200 draft → active» на свою Ф.4;
#  Г — итог плана 114.4.1 — частичное закрытие, Ф.1;
#  Д — глава ссылается на блок как на действующую норму.
set -uo pipefail
cd "${NOVA_REPO_ROOT:?укажи корень репозитория}"
echo "--- А. статус D200:";   grep -nF -- '> **Status:** 🆕 draft (финализируется в Ф.4).' spec/decisions/02-types.md
echo "--- Б. реализация:";    grep -nF -- '> 2026-07-24):** реализовано целиком. Парсер (`parser::parse_const_decl`)' spec/decisions/02-types.md
echo "--- В. план 114.4.1:";  grep -nF -- '- D200 draft → active в `spec/decisions/02-types.md`.' docs/plans/114.4.1-associated-constants.md
echo "--- Г. итог плана:";    grep -nF -- '> **Status:** 🟢 PARTIAL CLOSURE — Ф.1 record-field closed; Ф.2 sum-type' docs/plans/114.4.1-associated-constants.md
echo "--- Д. глава:";         grep -nF -- '[D200](decisions/02-types.md#current-d200)' spec/modules.md
