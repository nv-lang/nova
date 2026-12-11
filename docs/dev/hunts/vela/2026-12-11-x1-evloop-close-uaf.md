# Обход цикла на выходе закрывает освобождённый запрос процесса: корень — неудачный спавн

КЛЕТКА | process.c | В8
КЛЕТКА | eventloop.c | В8

Повод: переделка Vela по восьми инвариантам (приказ владельца 2026-12-08),
нить X1, задача «Падение на выходе: use-after-free запроса процесса в
evloop-close» — запись реестра `docs/plans/221.1-bug-sweep.md` «На выходе
программы обход цикла закрывает память запроса процесса…» (нить CZ3, отчёт
`2026-12-09-cz3-cancel-child-body.md`). Дерево до правок — база
`af68bd78c`. Правка — `7e1c9cd74`.

## Находки

НАХОДКА | В8 | process.c | process-spawn-fail-handle-leaves-loop | process_spawn_fail_handle_leaves_loop | на пути `rc != 0` запись запроса освобождена, а хэндл остался в списке цикла (libuv снимает его только через uv_close) | освобождение записи разведено с членством её хэндла в списке цикла | ИСПРАВЛЕНО `7e1c9cd74`

НАХОДКА | В8 | nova-cli/src/main.rs | stdout-lane-hides-abort | process_spawn_fail_handle_leaves_loop | дорожка EXPECT_STDOUT принимает любой код выхода, падение идёт после последней строки | проверка не проверяет; CU зелёный на дереве с дефектом | ИСПРАВЛЕНО базой `aa98c6ded` (№2090, вне нити), запись в реестре

НАХОДКА | В8 | nova-cli/src/main.rs | test-build-missing-dir | io_ready_wins_process_wait | nova test-build одиночного файла: каталог nova_tests-<pid> не создан, CODEGEN-FAIL 3 из 3, 5 из 5 | проверка не собирает | ИСПРАВЛЕНО базой `aa98c6ded` (№2090, вне нити), запись в реестре

## Разбор по строкам (база `af68bd78c`)

Жизненный цикл `NovaProcessReq` (`process.c:81–89`): выделяет
`os_process_run` (строка 226, `nova_alloc_uncollectable`, две единицы
владения — ожидающий и цепочка exit/close), освобождает `_proc_release`
(строки 96–101) тем, кто снимает последнюю единицу.

Успешный процесс: `_proc_exit_cb` (114–119) → `uv_close(_proc_close_cb)` →
`uv__finish_close`: хэндл снят со списка цикла ДО close_cb → `_proc_close_cb`
(103–108) будит и снимает единицу цепочки; ожидающий снимает свою в
`os_process_run` (319 или 326). Здесь владение и членство разведены верно.

Неудачный спавн — носитель дефекта. libuv `uv_spawn`
(`libuv/src/unix/process.c`): `uv__handle_init` (991) вставляет хэндл в
список цикла до запуска ребёнка; при ошибке exec хэндл не активируется
(1036–1057), со списка снимается только на ошибке stdio-слота (1075–1076).
`uv_spawn` возвращает ошибку и ждёт `uv_close`. `os_process_run` на
`rc != 0` (288–294): `owners = 1`, `_proc_release` — запись освобождена,
хэндл в списке указывает на неё.

Порядок на выходе: `main` → `nova_runtime_shutdown` (воркеры
присоединены) → `nova_evloop_close` (`eventloop.c:126`): `uv_loop_close` =
`UV_EBUSY` → `uv_walk` → `_evloop_close_walk_cb` (119–124): `uv_is_closing`
читает освобождённые флаги, `uv_close` → `switch (handle->type)`, `default:
assert(0)` (`core.c:234`). Обходчик однопоточный: гипотеза CZ3 о снимке
списка против `uv__finish_close` на другом потоке строками кода опровергнута.

Точное чередование, пойманное трассой (проба `trace-walk`):
`X1 spawn-fail req=0x765e46aaaf20 flags=8 pid=0` → последняя строка вывода →
`X1 walk h=0x…af20 type=0 flags=0` → `uv_close: Assertion '0' failed`, код 134.

Почему «1 из 6» и только под нагрузкой: без нагрузки падение ЕСТЬ всегда,
но дорожка `EXPECT_STDOUT` его не видит (код выхода не проверяется).
Отказ CU виден, только когда раннер ловит падение иным путём — на базе пойман
1 из 10 (RUN-FAIL, load 31), 0 из 30 при load 15–17.

## Что сделано

`process.c`, путь `rc != 0` в `os_process_run`: хэндл закрывается
(`uv_close(…, _proc_spawn_fail_close_cb)`), две единицы сохраняются,
close_cb снимает единицу цепочки — форма пути отказа `Proc.start` того же
файла (922–935). `eventloop.c` не менялся: обходчик не обязан отличать
освобождённую память от хэндла. Правило В8: остановка — выход из `main`, он
не должен падать.

Носитель: `spec_tests/conformance/standalone/process_spawn_fail_handle_leaves_loop.nv`
(неудачный спавн, затем 40 настоящих; `EXPECT_STDOUT` + `EXPECT_EXIT_CODE 0`).

## Свидетельство

Пробы: `docs/dev/hunts/vela/probes/2026-12-11-x1-evloop-close-uaf/`
(`README.md`, в каждой — `cmd.sh`). Режим `NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0`.

| Носитель | База `af68bd78c` | Откат патча (`git apply -R`) | С правкой `7e1c9cd74` |
|---|---|---|---|
| `process_spawn_fail_handle_leaves_loop`, дорожка выхода (`--full`) | RED 10 из 10 (в отдельной выгрузке — 5 из 5), `NEG-WRONG-EXIT` | RED 10 из 10 | GREEN 10 из 10, 10 из 10 |
| та же программа, ручная сборка с трассой | SIGABRT `uv_close: Assertion '0' failed`, 134 | — | PASS, 0 |
| CU `d324_os_env_args_cwd_test` (`--filter d453`) | 0 из 30 (load 15–17), 1 из 10 (load 31) | — | 30 из 30 (load 17), GREEN |
| фикстура обычной дорожкой (без `--full`) на базе | SKIP (дорожка выхода) | — | SKIP |

Группы (`nova test spec_tests std --filter <группа> --full --timeout 60`, то
же дерево): `process` 5/0, `os_process` 1/0, `d324` 1/0, `exit` 30/0,
`runtime_exit` 2/0 (load 22–27). `std` целиком и TSan — в доборе ниже.

## Свидетельство после слияния базы `aa98c6ded` (дерево `f4b7d92a3`)

Тот же режим, load перед этапом ниже 24 (гейт перед каждым этапом).

| Что | Результат | Load на старте / в конце |
|---|---|---|
| носитель на базе `aa98c6ded` (фикстура скопирована), `--full` | RED 5 из 5 — `NEG-WRONG-EXIT` | 40 / — (гейт сработал неверно, прогон шёл под нагрузкой; совпадает с 10 из 10 при load 15) |
| носитель с правкой, `--full` | GREEN 10 из 10 | 28 / 10 |
| CU `d324_os_env_args_cwd_test` (`--filter d453`) | GREEN 30 из 30 | 10 / 11 |
| `process`, `os_process`, `d324`, `exit`, `runtime_exit` (`--full`) | 5/0, 1/0, 1/0, 30/0, 2/0 | 6–12 |
| `std` целиком, три прогона (обычные дорожки) | 884 PASS / 10 FAIL / 1176 SKIP в каждом; красное одно и то же: 9 `CODEGEN-FAIL` в `spec_tests/soundness` и `spec_tests/p270` (`E_D78_MODULE_PATH_MISMATCH` — фикстуры Nova, рантайма не касаются; одиночно при load 7–11 красны так же) и `p1857_long_path_fs_ops` (запись реестра о длине cwd, 121 символ в этой рабочей копии) | 7 / 27; 27 / 32; 32 / 45 |
| `deadline_interrupts_lookup` (TIMEOUT в одном прогоне под load 44) | одиночно PASS | 11 |
| TSan (`scripts/tools/tsan-smoke.sh`): `process_spawn_fail_handle_leaves_loop`, `m2211_2050_pre_cancel_process_wait` | clean, 0 отчётов | ~30 |
| TSan: `io_ready_wins_process_wait` | 1 отчёт: `_nova_goready_dispatch` (`nova_sched.h:218` чтение / `:220` запись) — `_pc_note_exit` (`process.c:755`) против `_nova_driver_sleep_close_cb` (`driver.c:818`); в изменённых правкой функциях кадров нет | ~30 |

Попутное наблюдение без диагноза: гонка `_nova_goready_dispatch` — вне
территории нити (`nova_sched.h`, `driver.c`), в реестре отдельной записи не
заводил; координатору передано в итоговом сообщении. Моя цепочка прогонов после слияния оборвалась
на первом TSan-этапе (процесс исчез, вывода нет; причина неизвестна) — TSan
повторён вручную, числа выше оттуда.

## Свидетельство после слияния второй базы `a68adfccb` (дерево `6ab34a5cc`)

В базе пришли правки `nova_sched.h` и `driver.c` (X2), рантайм пересобран.
Load ниже 24 на старте каждого этапа.

| Что | Результат |
|---|---|
| носитель на базе `a68adfccb`, `--full` | RED 5 из 5 |
| носитель с правкой, `--full` | GREEN 10 из 10 |
| CU `d324_os_env_args_cwd_test` (`--filter d453`) | GREEN 30 из 30 |
| `process`, `os_process`, `d324`, `exit`, `runtime_exit` | 5/0, 1/0, 1/0, 30/0, 2/0 |
| `std` целиком, один прогон | 884 PASS / 10 FAIL / 1176 SKIP — те же 9 `E_D78_MODULE_PATH_MISMATCH` и `p1857_long_path_fs_ops`, новых красных нет |
| TSan: `process_spawn_fail_handle_leaves_loop` | clean, 0 отчётов |
| TSan: `io_ready_wins_process_wait` | 1 отчёт, тот же сайт `_nova_goready_dispatch` против `_nova_driver_sleep_close_cb` — правки X2 его не сняли |

Третья база `f95bc5e32` (дерево `21ab8e640`) изменила только раннер и bench,
рантайм тот же. Перепроверка: носитель GREEN 10 из 10 (load 8), CU 30 из 30
(load 20), пять групп 5/0, 1/0, 1/0, 30/0, 2/0, `std` один прогон — 884 / 10 /
1176, те же десять чужих красных (load 8 на старте, 43 в конце).

## Не сделано

- `eventloop.c`: отдельная защита обходчика не внесена — класс закрыт на
  стороне владельца хэндла; чужие хэндлы, освобождённые без `uv_close`, он
  по-прежнему не отличит.
- Запись запроса при неудачном спавне теперь живёт до close_cb; если после
  отказа цикл ни разу не бежал и программа кончилась, close_cb не зовётся —
  утечка нескольких сотен байт на выходе процесса. Не измерял.
- Раннер: находка о дорожке `EXPECT_STDOUT` — запись в реестре, вне
  территории; `nova test-build` починен базой `aa98c6ded`.
