# Пробы отчёта `2026-12-11-x1-evloop-close-uaf`

Запуск: `NOVA_REPO_ROOT=<корень> bash docs/dev/hunts/vela/probes/2026-12-11-x1-evloop-close-uaf/<проба>/cmd.sh`.
Число повторов — `N=<число>` (по умолчанию 5 или 10, см. в скрипте); рабочие
каталоги — под `TMPDIR_ROOT` (по умолчанию `/tmp`). Все прогоны с
`NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0`, `ulimit -c 0`.

| Проба | Что делает | Дерево без правки | С правкой `7e1c9cd74` |
|---|---|---|---|
| `process-spawn-fail-handle-leaves-loop` | носитель (фикстура `process_spawn_fail_handle_leaves_loop`) дорожкой выхода, `--full` | RED 5 из 5 — `NEG-WRONG-EXIT` | GREEN |
| `trace-walk` | копия рантайма с тремя отпечатками, ручная сборка носителя, один прогон; нужен `compiler-codegen/target/debug/nova-codegen` и `target/libuv-cache` | обход встречает адрес освобождённого запроса (`type=0 flags=0`), SIGABRT в `uv_close` | отпечаток неудачного спавна не ставится (скрипт останавливается: путь изменился) |
| `merged-os-cu` | сливной CU `std/src/os` (`--filter d453`) | зелёный без нагрузки; 1 из 10 RUN-FAIL при load 31 | GREEN |
| `stdout-lane-hides-abort` | носитель двумя дорожками: обычной и выхода | обычная — SKIP (дорожка выхода без `--full`), выхода — `NEG-WRONG-EXIT` | PASS |
| `test-build-missing-dir` | `nova test-build` одного файла | CODEGEN-FAIL 5 из 5 | PASS 3 из 3 — раннер переписан базой `aa98c6ded` (№2090), вне нити |

Пробы `process-spawn-fail…`, `stdout-lane…` и `trace-walk` на дереве без
правки запускались на отдельной выгрузке базы `af68bd78c`, в которую файл
фикстуры скопирован (в базе его нет).
