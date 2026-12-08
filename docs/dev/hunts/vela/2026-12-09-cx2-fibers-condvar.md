# Ядро ожиданий: Condvar «готовность побеждает отмену», выход из `main` как единственная остановка, повтор отмены в join

КЛЕТКА | sync_condvar.h | В6
КЛЕТКА | runtime.c | В8
КЛЕТКА | fibers.h | В5
КЛЕТКА | fibers.h | В6

Повод: переделка Vela под восемь правил ожидания (приказ владельца
2026-12-08), нить CX2, задача «ядро: Condvar, ожидание детей и остановка
 пула, повтор отмены»; дополнение владельца 2026-12-09 — выход из `main`
единственная остановка. Дерево до правок — база `276f2de1a`. Правки:
`sync_condvar.h` (`edc2a653b`), `runtime.c` (`91afca814`), `fibers.h`
(`c5dac9f08`). Счётчики `check-vela-wait-discipline.sh` не двигались:
`wake_by_slot 0`, `spin_yields 0`, `cancel_fanout_calls 1`,
`worker_wake_sends 3`, `resume_sites 3` — база храповика не тронута.

## Находки

НАХОДКА | В6 | sync_condvar.h | condvar-notified-before-cancel | condvar-notified-before-cancel | `notify_one` под `cv->mu` пишет NOTIFIED и снимает запись с очереди | после возврата из ожидания `_nova_condvar_throw_cancel` бросал CANCEL по одному флагу области, слово исхода не читалось | уведомление, пришедшее раньше отмены, оборачивалось в CANCEL: код после `wait` не шёл, результат терялся

НАХОДКА | В8 | runtime.c | exit-live-sleeping-child | exit-live-sleeping-child | главный файбер зовёт `runtime.shutdown()`: `nova_runtime_shutdown` переводит пул в STOPPING и зовёт `uv_thread_join` по всем воркерам | воркер сидит во вложенном join (`nova_supervised_run_impl`), насос области при STOPPING не ждёт, но join не кончается — ребёнок не отменён | вызов не возвращается: висение

НАХОДКА | В6 | fibers.h | cancel-after-walk-sleep | cancel-after-walk-sleep | отмена области ставит флаг и обходит спящих | сон дитяти после обхода (или после пробуждения) находит флаг и по №2146 оставляет заметку, возвращается | заметку читает только кадр-владелец прерванного блока (`NOVA_DIRECT_AFTER`); в теле дитяти такого кадра нет — дитя бежит дальше. НЕ ИСПРАВЛЕНО

НАХОДКА | — | раннер | exit-live-sleeping-child | exit-live-sleeping-child | фикстура с `EXPECT_EXIT_CODE` без `EXPECT_TIMEOUT_MS` виснет | раннер убивает программу и печатает `PASS ... (exit-code 0)` | висение проходит дорожку exit-code. НЕ ИСПРАВЛЕНО

## Что сделано

- **Condvar (В6).** `_nova_condvar_finish(cancel, outcome)`: слово исхода
  читается один раз, после возврата мьютекса вызывающему. NOTIFIED / TIMED_OUT
  — возврат результата, отмена остаётся на области до следующей точки
  приостановки. INTERRUPTED — бросок CANCEL из ядра. Под маской — заметка.
- **Остановка (В8).** Пользовательский код всегда идёт в корутине; точка
  остановки зовётся без бегущей корутины из эпилога `main` (`emit_c.rs:31232`)
  и из `atexit`. Всякий вызов из корутины возвращается сразу. Цикл join в
  `fibers.h` не менялся: состояние «пул STOPPING под живым join» недостижимо.
- **Повтор отмены (В5).** Из цикла join снята ветка повтора каждые 20 мс;
  остаётся один запрос на необнуленный флаг области.

## Свидетельство

Пробы: `NOVA_REPO_ROOT=<корень> bash docs/dev/hunts/vela/probes/2026-12-09-cx2-fibers-condvar/<проба>/cmd.sh`.
Все прогоны с `NOVA_GC_INCREMENTAL=0` (режим: GC без инкрементальности) и
`NOVA_CACHE=0`; фикстуры — `nova test spec_tests --filter <имя> --full`.
«До» — патч откачен командой `git apply -R` на том же дереве.

| Проба / фикстура | До (база `276f2de1a`) | С правкой |
|---|---|---|
| `condvar-notified-before-cancel` / `condvar_notified_before_cancel` | VIOLATION 1, 0 из 10 | проходит 10 из 10 |
| `condvar_empty_wake_reparks`, `masked_cancel_condvar_wait_for`, `condvar_state_after_cancel` | 10 из 10 (не менялись) | 10 из 10 каждая |
| `exit-live-sleeping-child` / `runtime_exit_live_sleeping_child` | висение: TIMEOUT 0 из 5; бинарник напрямую — висение 3 из 3 при `NOVA_MAXPROCS` 1, 2, 4, 20 | проходит 5 из 5, проба 5 из 5 |
| `runtime_exit_wake_after_stop` | «detached ran» нет (пул остановлен, будление отказано), 0 из 5 | 5 из 5 |
| `runtime_shutdown_one_worker_wake_queue` | заметки нет, 0 из 3 | 5 из 5 |
| `runtime_shutdown_from_worker_fiber` | 5 из 5 | 5 из 5 |
| `vela_idledump_timer_outlives_worker` | 5 из 5; саботаж закрытия таймера: SIGSEGV 5 из 5 напрямую, `NEG-WRONG-EXIT` в раннере | 5 из 5 |
| `cancel-after-walk-waits` / `cancel_after_walk_interrupts_waits` | 10 из 10 (с повтором) | 10 из 10 (без повтора), проба 10 из 10 |
| то же, саботаж: проверка флага на входе ожидания Condvar убрана | TIMEOUT 3 из 3 — и с повтором, и без | — |
| `cancel-after-walk-sleep` (проба) | `ran past: true`, 5 из 5 | 5 из 5 — не исправлено |

Выход из `main` с живым спящим ребёнком БЕЗ явного вызова на базе не виснет:
четыре формы (вложенная область со сном, область со сном, область с приёмом
канала, три уровня вложения), по 5 прогонов при `NOVA_MAXPROCS=2` и без
лимита — 0 висений из 40. Висение воспроизводится только с явным
`runtime.shutdown()`, и именно его снимает правка.

Регрессия группами (`--full --timeout 40`), без повтора отмены: `item19` 3,
`supervised` 12, `deadline` 8, `timeout` 15, `sleep` 13, `nested` 35,
`orphan` 4, `detach` 18, `exit` 24, `shutdown` 3 — все зелёные; `cancel` —
55 из 56.

## Правила по строкам

- **В6.** `_nova_condvar_wait_park` возвращает слово записи; `_nova_condvar_finish`
  — единственный читатель: `outcome != INTERRUPTED` → возврат; иначе
  `nova_sync_cancel_scope()` → бросок; иначе заметка (маска, прерывание слота).
- **В8.** `nova_runtime_shutdown`: `mco_running() != NULL` → заметка и возврат.
  Слова состояния пула (`_pool_state`) не менялись; `STOPPING`/`STOPPED` теперь
  достижимы только после возврата `main`.
- **В5.** `nova_supervised_run_impl`: запрос предка поднимается один раз —
  когда `q->cancel_requested` ещё не стоит; ветка `_r3_redeliver_ns` удалена.

## Детектор гонок

`scripts/tools/tsan-smoke.sh` по одной фикстуре (гейт `tsan_concurrency.sh`
останавливается на первой неудачной), `NOVA_GC_INCREMENTAL=0`:

| Фикстура | Отчётов TSan |
|---|---|
| `condvar_notified_before_cancel`, `condvar_empty_wake_reparks`, `masked_cancel_condvar_wait_for`, `runtime_exit_live_sleeping_child`, `runtime_exit_wake_after_stop` | 0 на каждой |
| `cancel_after_walk_interrupts_waits`, без повтора отмены | 13 |
| `cancel_after_walk_interrupts_waits`, с повтором (патч откачен) | 10 |

Все отчёты последней — зарегистрированный класс «отмена против выхода
области» (`nova_scope_free_slot:1400` и `nova_scope_alloc_slot:1329` против
`nova_runtime_cancel_worker_fibers`, `runtime.c:3018`) плюс сообщение об
ошибке дитяти (`nova_fiber_report_atomic_kinded:3167`); те же четыре сайта
с повтором и без, строки не менялись. Новых сайтов нет. Полный гейт
`tsan_concurrency.sh` не гонялся — только эти семь фикстур.

## Конфликт, не решённый здесь

`mutex_cancel_mask_handoff` — тот же порядок, что и новый носитель: A
уведомлён, затем отменён, затем получает мьютекс. Фикстура требует CANCEL
(«A ran past its cancelled wait»); решение §16.1 возвращает Notified. План 298
пишет, что фикстура «остаётся без правок». Два уровня разошлись — фикстура здесь
не правлена, на этом дереве красна (группа `cancel`, 2 из 2). Инвариаты 1 и 2
фикстуры (очередь не сжимается до отпирания владельца, запись ушедшего не
остаётся в очереди) с правкой держатся — краснит только строка «ran past».

## Что этой работой НЕ сделано

- **Сон дитяти отменённой области** — дефект найден носителем, не исправлен:
  бросок из сна ломает `Once.call_once` (построен на заметке №2146,
  `sync_primitives.h` — файл другой нити), доставки заметки в точки safepoint
  недостаточно (кодоген убирает проверку в листовых функциях). Нужно решение
  владельца/интегратора; проба в дереве.
- **Норма.** `spec/decisions/06-concurrency.md` и
  `docs/guide/structured-concurrency{,.ru}.md` ещё описывают `runtime.shutdown()`
  как остановку по вызову. §16.1 не правился (делает координатор); реализована
  формулировка: «выход из `main` — единственная остановка; рантайм ждёт
  корневую область без срока, join кончается по правилам области; вызов
  `runtime.shutdown()` силы не имеет».
- **Ожидание детей «до срока».** Первая редакция задачи просила срок; решение
  владельца 2026-12-09 его сняло («без срока»). Ребёнок, который не реагирует
  на отмену (например, бесконечная маска), на выходе ждёт вечно — свойство
  нормы, не проверялось прогоном.
- **Дорожка `exit-code` пропускает зависшую программу** — найдено по пути,
  раннер не тронут; почему код убитого читается как 0, не разобрано.
- **Пробы выхода из `main` под нагрузкой** (20+ параллельных запусков) не
  гонялись: все числа — последовательные прогоны.
- **Файлы `nova_sched.h`, `sync_primitives.h`, `channels.h`** не менялись.
