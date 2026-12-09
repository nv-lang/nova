<!-- SPDX-License-Identifier: CC-BY-4.0 -->
Пробы нити CZ3, отчёт `../../2026-12-09-cz3-cancel-child-body.md`.

Запуск: `NOVA_REPO_ROOT=<корень> bash docs/dev/hunts/vela/probes/2026-12-09-cz3-cancel-child-body/cmd.sh [N]`.

Каждая проба — каталог `<имя>/<имя>.nv` (модуль назван с подчёркиваниями:
`cancel-child-body-exits` -> `cancel_child_body_exits_probe`). Четыре пробы
из первых — копии фикстур корпуса (`cancel_sleep_child_body_exits`,
`cancel_child_waits_leave_body`, `cancel_child_io_fs_waits_leave_body` —
`read` / `write_all` / `recv_from` / FIFO-open в теле дитяти, добор
2026-12-09 на слитом дереве; `once_call_once_body_cancelled`). Последняя,
`barrier-action-cancel-kind.nv`, — `barrier_action_cancelled_breaks_round`
без `Supervisor = stop`: носитель не принят, в корпус не положена. Пятая копия —
`cancel_after_walk_interrupts_waits` (`cancel-after-walk-interrupts-waits`):
сама зелёная, под детектором гонок даёт отчёты трёх сайтов (строки — в
отчёте).
