# Сведение Vela: второе будение диспетчеризует файбер, которого держит дверь точки 6

КЛЕТКА | sync_primitives.h | В1
КЛЕТКА | sync_primitives.h | В3
КЛЕТКА | park_core_deferred_dispatch.nv | В3

Повод: задача CX9 — после слияния нити ядра (`df59bb385`, пара
`nova_goready_deferred` / `nova_goready_dispatch_pending` и дверь точки 6) с
нитью примитивов (`065caba9c`, `NOVA_DWAKE` / `NOVA_DWAKE_EXIT`) фикстура
`park_core_deferred_dispatch.nv` красна на базе. Дерево до правок — база
`6853c5cde`. Правка: `sync_primitives.h`, `_nova_dwake_add`. Счётчики
`check-vela-wait-discipline.sh` не двигались: `wake_by_slot 0`,
`spin_yields 0`, `cancel_fanout_calls 1`, `worker_wake_sends 3` — база
храповика не тронута. Все прогоны с `NOVA_CACHE=0` и
`NOVA_GC_INCREMENTAL=0` (режим: GC без инкрементальности).

## Находки

НАХОДКА | В3 | sync_primitives.h | second-wake-under-door | second-wake-under-door | база: `_nova_dwake_add` звал `nova_goready_deferred` и считал будение выигранным по статусу `READY_DEFERRED`; дверь точки 6 держит файбер в том же статусе, узел его остаётся в реестре | второе будение под замком будителя принимало чужой статус за свой выигрыш и ставило ожидающего в очередь под этим замком | `attempted` записан за 100 мс сна будителя: VIOLATION 0 из 12

НАХОДКА | — | park_core_deferred_dispatch.nv | second-wake-under-door | second-wake-under-door | фикстура судит только путь второго будения: дверь сидит на хвосте диспетчеризации, который оба порядка проходят | саботаж «диспетчеризовать сразу под замком» фикстурой не виден | саботаж 10 из 10 зелёные; порядок «сразу» судят `mutex_wake_deferred_dispatch` и `semaphore_wake_deferred_dispatch`. Фикстура не менялась

## Что сделано

- **Решение по правилу, а не по фикстуре.** Код примитивов нарушал В1/В3:
  «выиграл» определялся статусом файбера, а статус не называет владельца.
  `_nova_dwake_add` теперь сам зовёт `_nova_goready_elect` (тело
  `nova_goready_deferred`, с сохранённым результатом выборки) и помнит файбер
  только при своём выигрыше. Проигравшее будение ничего не должно.
- **Комментарий пакета** переписан: прежнее «второй будитель может завершить
  передачу первого раньше» больше не верно и не нужно.
- **Фикстура не менялась:** устаревшего порядка она не кодирует. Её шапка
  верна и для реестра узлов: «будение встречает того, кто ещё не припарковался,
  — no-op» теперь «проигравшая выборка».
- **Запись реестра:** `docs/plans/221.1-bug-sweep.md`, `№TBD`.

## Что не сделано

- `fibers.h` и `nova_sched.h` не трогались. Координатору на заметку: дверь
  точки 6 (`nova_sched.h:216-224`) держит `READY_DEFERRED` как статус без
  владельца — любой, читающий статус как «моя передача», повторит этот класс.
  `nova_goready_deferred` ничего не возвращает, поэтому `_nova_dwake_add`
  повторяет её тело (две строки); нового входа в `nova_sched.h` не просит.
- Полный корпус (`nova test spec_tests std` запустил его целиком, 2,3 ч
  суммарного времени): 11 красных, из них 8 (`soundness`, `p270/f2_display_baseline`)
  одинаково красны на базе без правки; `p1857_long_path_fs_ops` — известная;
  `m2211_2048_nested_pump_enclosing_fiber` красна в полном прогоне и зелёна
  адресно; одиннадцатое имя обрезано в журнале — не сверял.
- **TSan** (`scripts/guards/tsan_concurrency.sh`): `park_core_deferred_dispatch`,
  `mutex_wake_deferred_dispatch`, `semaphore_wake_deferred_dispatch` — 0 отчётов,
  каждая clean.

## Свидетельство

Пробы: `NOVA_REPO_ROOT=<корень> bash docs/dev/hunts/vela/probes/2026-12-09-cx9-deferred-dispatch/second-wake-under-door/cmd.sh`.
«До» — патч откачен командой `git apply -R` на том же дереве.

| Проба / фикстура | До (база `6853c5cde`) | С правкой |
|---|---|---|
| `second-wake-under-door` (проба, 10 запусков бинарника) | VIOLATION 0 из 10 | 10 из 10 |
| `park_core_deferred_dispatch` (раннер, `--filter`) | 0 из 12 (и 0 из 6 до начала работы) | 12 из 12 |
| то же, саботаж: `_nova_dwake_add` → `nova_goready(co)` сразу под замком | — | 10 из 10 зелёная: фикстура этот порядок не судит |
| фильтры `park`, `wake`, `ready`, `mutex`, `lock`, `sema`, `condvar`, `wake_deferred`, `stress`, `cancel` | не гонялись | fail 0 в каждом |

Чередование снято временными отпечатками слова в `nova_sched.h` /
`sync_primitives.h` (в дерево не попали): второе будение видит `word=5`
(`READY_DEFERRED`), после него — `[DISP] word=0 armed=0` на потоке будителя,
дальше ожидающий стоит в очереди `m` (`word=4`).
