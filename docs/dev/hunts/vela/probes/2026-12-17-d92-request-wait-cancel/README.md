<!-- SPDX-License-Identifier: CC-BY-4.0 -->
Пробы охоты `../../2026-12-17-d92-request-wait-cancel.md`: ожидания запросов
(`CancelToken.wait`, `AppEvents.wait_shutdown_request`) под структурной
отменой и счётчики стража дисциплины ожидания на ленивом обработчике
сигналов (`eventloop.c`).

Запуск: `NOVA_REPO_ROOT=<корень> bash docs/dev/hunts/vela/probes/2026-12-17-d92-request-wait-cancel/cmd.sh [N]`
и `NOVA_REPO_ROOT=<корень> bash docs/dev/hunts/vela/probes/2026-12-17-d92-request-wait-cancel/lazy-wait-guard/cmd.sh`.

Каждая проба — каталог `<имя>/<имя>.nv` (модуль назван с подчёркиваниями и
суффиксом `_probe`). В каждой пробы тело после ожидания пишет в отдельную
ячейку; `VIOLATION` в выводе означает, что код после прерванного ожидания
исполнился.
