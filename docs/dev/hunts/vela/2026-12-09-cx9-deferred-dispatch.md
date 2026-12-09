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

Пробы: `NOVA_REPO_ROOT=<корень> bash docs/dev/hunts/vela/probes/2026-12-09-cx9-deferred-dispatch/<проба>/cmd.sh`.
«До» — патч откачен командой `git apply -R` на том же дереве.

| Проба / фикстура | До (база `6853c5cde`) | С правкой |
|---|---|---|
| `second-wake-under-door` (проба, 10 запусков бинарника) | VIOLATION 0 из 10 | 10 из 10 |
| `no-second-wake` (проба-различитель: та же фикстура без второго будения) | 10 из 10 | 10 из 10 — краснит именно второе будение, не само удержание |
| `condvar-notify-twice` (проба: `notify_one` + `notify_all` из одной критической секции Condvar) | 10 из 10 | 10 из 10 — через примитив записи уже сняты, подхватывать нечего; красной стороны нет, проба — регрессионный свидетель |
| `park_core_deferred_dispatch` (раннер, `--filter`) | 0 из 12 (и 0 из 6 до начала работы) | 12 из 12 |
| то же, саботаж: `_nova_dwake_add` → `nova_goready(co)` сразу под замком | — | 10 из 10 зелёная: фикстура этот порядок не судит |
| фильтры `park`, `wake`, `ready`, `mutex`, `lock`, `sema`, `condvar`, `wake_deferred`, `stress`, `cancel` | не гонялись | fail 0 в каждом |

Чередование снято временными отпечатками слова в `nova_sched.h` /
`sync_primitives.h` (в дерево не попали): второе будение видит `word=5`
(`READY_DEFERRED`), после него — `[DISP] word=0 armed=0` на потоке будителя,
дальше ожидающий стоит в очереди `m` (`word=4`).

## Хвост: класс закрыт по всему дереву (слитое дерево)

Дерево: ветка после слияния базы `67a6b0a4b` (merge-коммит `330fba2d2`, без
конфликтов). Строки — по этому дереву. Вопрос к каждому сайту один: читает ли
он статус `READY_DEFERRED` (или то, во что его переводит `nova_park_state_load`)
как «мою передачу» — и действует ли по нему.

**Итог: сайтов, принимающих чужое удержание за своё, в дереве нет.** Носителей
RED→GREEN сверх `second-wake-under-door` не появилось, записей вне территории
не потребовалось. Вне `nova_sched.h` и `fibers.h` статус буквально читает одно
место — исправленный `_nova_dwake_add`.

Всюду, где будитель идёт через `nova_goready(co)` или `_nova_goready_elect`, ответ
даёт одна строка: `_nova_goready_elect` (`nova_sched.h:255-281`) выигрывает только
CAS `DESC → IDLE`; `PARKED`/`RUNNING` без токена получает токен; всякое иное
слово, включая `READY_DEFERRED`, падает в `return false` (`:280`). Проигравшее
будение ничего не ставит в очередь и ничего не помнит.

| Сайт | Что делает со статусом | Почему чужое удержание не принимает | Чем подтверждено |
|---|---|---|---|
| `nova_sched.h:216-225`, `_nova_goready_dispatch`, дверь точки 6 | пишет `IDLE → READY_DEFERRED` без своей выборки | вызывается только из хвоста выигранного будения (`:323`, `:332`, `:714`; `fibers.h:3005` — после своего CAS); файбер помнится в `scope` двери, держит только фикстура (`armed == 0` в производстве) | `park_core_deferred_dispatch` |
| `nova_sched.h:311-316`, `nova_goready_deferred` | пишет `READY_DEFERRED` после `_nova_goready_elect` | пишет только выигравший; внешних зовущих нет | строки |
| `nova_sched.h:320-324`, `nova_goready_dispatch_pending` | CAS `READY_DEFERRED → IDLE` без выборки | снимает статус, а не читает его как выигрыш; зовущие три, и каждый называет файбер, взятый по собственному выигрышу (строки ниже) | строки |
| `nova_sched.h:484`, `park_door_release` → `dispatch_pending` | тот же CAS | файбер — `scope` самой двери: дверь завершает своё удержание | `park_core_deferred_dispatch` |
| `sync_primitives.h:975-976`, `_nova_dwake_add` | выборка, затем запись `READY_DEFERRED` | помнит файбер только при своём выигрыше (правка CX9) | `second-wake-under-door`: 0 из 10 → 10 из 10 |
| `sync_primitives.h:981`, ветка без памяти в `_nova_dwake_add` | `dispatch_pending` под замком | тот же вызов, строкой ниже собственного CAS `:976` | строки |
| `sync_primitives.h:997`, `_nova_dwake_flush` | `dispatch_pending` по пакету | пакет наполняется только в `:975-976`; между выигрышем и flush файбер в `IDLE`/`READY_DEFERRED`, вне очередей, и его никто не двигает | строки |
| 15 зовущих `_nova_dwake_add` (`sync_semaphore.h:152, 443`; `sync_countdown_latch.h:140, 176`; `sync_primitives.h:1256, 1457, 3551, 3562`; `sync_barrier.h:255, 271, 337`; `sync_condvar.h:296, 695, 716`) | через `_nova_dwake_add` | статус не читают | строки |
| `nova_sched.h:330-332`, `nova_goready`, и все зовущие: `channels.h:101, 322, 397, 434`; `sync_primitives.h:2437`; `driver.c:534, 559, 818`; `runtime.c:3117, 3143` | через `_nova_goready_elect` | `READY_DEFERRED` → `false`: файбер уже разбужен, диспетчеризацию должен тот, кто удерживает | строки; `no-second-wake` 10 из 10 |
| `nova_sched.h:699-715`, `nova_sched_wake_registered` (и fan-out отмены `:1353`, `nova_sched_wake`) | забирает узел под замком реестра, затем выборка | узел забран — второе обращение по слоту пусто; выборка `READY_DEFERRED` не выигрывает | `second-wake-under-door` (второе будение фикстуры идёт именно по слоту) |
| `fibers.h:2542-2553`, `nova_park_state_load` | переводит `READY_DEFERRED` в `NOVA_PARK_DISPATCHED` | именование, не действие; действие — у читателей ниже | — |
| `fibers.h:3507-3510`, фильтр `supervised_step` до resume | `DISPATCHED` не равно `WAIT`/`DESC` — файбер проходит фильтр к resume | фильтр его пропускает, но `nova_resume_fiber` (`fibers.h:2890`) держит один CAS `IDLE → RUNNING`; `READY_DEFERRED` его не проходит — `owned == false`, файбера не касаются | только строки: саботаж этого CAS (готов принять `READY_DEFERRED`) на копии фикстуры без M:N и при `NOVA_MAXPROCS` 0/1/4 даёт 10 из 10 зелёных — узел фикстурой не проходится, красной стороны нет |
| `fibers.h:3537-3548`, хвост `supervised_step` после resume | CAS `RUNNING → IDLE` | статус не `RUNNING` — CAS без результата | строки |
| `fibers.h:3003-3005`, хвост `nova_resume_fiber` | CAS `PARKED`+токен → `IDLE`, затем диспетчеризация | свой CAS, токен потребляет сам паркующийся | строки |
| `nova_sched.h:1487-1491`, `nova_sched_count_parked` | читает `WAIT`/`DESC` | интроспекция, счёт | строки |
| `runtime.c:575, 590, 609, 659, 712, 3658` | печать слова / имени статуса | дампы watchdog | строки |
| `runtime.c:1475, 1504` | запись `DEAD` / `IDLE` | пишущий владеет файбером после выигранного resume; статус не читает | строки |
| `sync_primitives.h:1063-1080`, `_nova_wake_hold_door_check` | читает пакет `dw`, не слово файбера | пакет — только свои выигрыши | строки |
| `process.c`, `net.c`, `emit_c.rs`, `nova-lsp` | — | читателей статуса и `nova_goready_deferred` нет (поиск по строкам) | поиск |

Замечание нити ядра (не дефект): фильтр `supervised_step` (`fibers.h:3507`)
судит «ждёт / не ждёт», а не «можно ли resume»; для `READY_DEFERRED` его держит
только CAS в `nova_resume_fiber` (`:2890`). Держит — но инвариант лежит не там,
где его ищет читатель фильтра. Проба с этим саботажем в дерево не положена:
красной стороны у неё нет, различать ей нечего.

Гипотеза (не подтверждена прогоном): узел `supervised_step` стал бы
носителем класса, если бы фильтр `:3507` когда-нибудь начал пропускать
удержанный файбер мимо CAS — например, при resume без выборки.

## Перепроверка на слитом дереве

Слияние базы `67a6b0a4b` — merge-коммит `330fba2d2`, конфликтов нет (ни по коду,
ни в реестре 221.1). Компилятор пересобран (`nova-cli/target/release/nova`).
Режим всех прогонов: `NOVA_CACHE=0`, `NOVA_GC_INCREMENTAL=0` (GC без
инкрементальности). Раннер — с приватным `TMPDIR` (см. «Ловушка прогона»).

| Что | Слитое дерево |
|---|---|
| `park_core_deferred_dispatch`, раннер, 12 запусков | 12 из 12 |
| красная сторона правки CX9: `git apply -R` патча `58f395907` по `sync_primitives.h`, три пробы | `second-wake-under-door` VIOLATION 10 из 10; `no-second-wake` 10 из 10; `condvar-notify-twice` 10 из 10 — как до правки, краснит именно второе будение |
| `io_ready_wins_tcp_read`, `io_ready_wins_process_wait` (другие пользователи двери точки 6; узел `driver.c`), раннер, по 12 запусков | 12 из 12 и 12 из 12 |
| `park_mutex_unlock_late_sleeper` (носитель CX8, дверь парка точка 7), раннер, 12 запусков | 12 из 12 |
| `mutex_wake_deferred_dispatch`, `semaphore_wake_deferred_dispatch`, раннер, по 12 запусков | 12 из 12 и 12 из 12 |
| проба `second-wake-under-door` | 10 из 10 |
| проба `no-second-wake` | 10 из 10 |
| проба `condvar-notify-twice` | 10 из 10 |
| проба CX8 `pmutex-unlock-late-sleeper` (`NOVA_MAXPROCS` 1 и 4, по 10 запусков на вариант) | `xchg` 10/10 и 10/10; `store_fence` 10/10 и 10/10; `store` 0/10 и 0/10; `loadstore` 0/10 и 0/10 — обе стороны держатся |
| фильтры `park`, `wake`, `ready`, `mutex`, `lock`, `sema`, `condvar`, `wake_deferred`, `stress`, `cancel` (`nova test spec_tests std --filter`) | PASS 14, 14, 4, 10, 24, 8, 7, 2, 9, 66; FAIL 0 в каждом |
| TSan: `park_core_deferred_dispatch`, `mutex_wake_deferred_dispatch`, `semaphore_wake_deferred_dispatch` | 0 отчётов, каждая clean |
| TSan, батарея гейта по умолчанию (35 фикстур), по одной на свежем codegen | 35 из 35: 0 отчётов, тайм-аутов нет |
| стражи `check-vela-wait-discipline`, `check-hunter-mark`, `check-ratchet-moves` | зелёные |
| `check-commit-language` | красный на тех же пяти унаследованных коммитах базы (`54b592c9b`, `33395d798`, `92b85c40e`, `00a177f61`, `7c6f0224d`); в `58f395907`, `2ab39c670`, `d0359d588`, `330fba2d2` кириллицы нет |

**Ловушка прогона (не дефект рантайма).** Первая серия `park_mutex_unlock_late_sleeper`
дала 9 из 12; все три падения — `CODEGEN-FAIL … failed to write
/tmp/nova_tests-<pid>/…c: No such file or directory`: рабочий каталог раннера в
`/tmp` исчезал между созданием и записью. Диск не заполнен (77%), каталог удаляет
не этот раннер — на машине параллельно работают другие нити. С приватным `TMPDIR`
та же серия даёт 12 из 12.

**Вторая ловушка (устаревший codegen).** `scripts/tools/tsan-smoke.sh` собирает
фикстуру отдельным бинарником `compiler-codegen/target/debug/nova-codegen`, а
`cargo build --release` в `nova-cli` его не трогает. После слияния базы этот
бинарник остался от дерева до слияния (собран в 03:49, правка `emit_c.rs` из CZ3 —
04:17). На нём батарея остановилась на `oncecell_body_cancelled_poison` и
`lazy_body_cancelled_poison`: пустой stdout, rc 101, `nova: unhandled Fail: scope
cancelled` — красная сторона CZ3, которой на слитом дереве уже нет (без
инструментации обе 5 из 5 зелёные). После `cargo build` в `compiler-codegen`
(07:32) те же две фикстуры и вся батарея — 0 отчётов. Первый проход гейта одним
запуском ещё раз остановился на 12-й (`masked_cancel_mutex_lock_for`, TIMEOUT 65 с
под инструментацией при load 20–35); по одной она проходит. Пересобирайте
`compiler-codegen` после каждого слияния, иначе TSan судит прошлое дерево. Журнал прошлого полного корпуса не сохранился
(`target/last-test-results.json` перезаписан коротким прогоном), поэтому
«одиннадцатая красная» ищется новым прогоном корпуса на слитом дереве —
раздел «Полный корпус» ниже.

## Полный корпус на слитом дереве

`nova test spec_tests std --format json`, дерево `d1e5f51ee` (слитие + правка
CX9 + комментарий `NovaOnceWaiter`), `NOVA_CACHE=0`, `NOVA_GC_INCREMENTAL=0`,
приватный `TMPDIR`. Прогон шёл МИМО слота `nova-heavy-slot` (по распоряжению
координатора: слот держал посторонний процесс). Старт при load 7, к концу
load 42 (`jobs=20`, машина общая); длительность 3,5 минуты (10:02–10:05).

Итог: 879 pass, 1174 skip, 12 красных — 11 fail и 1 timeout.

| Красные | Сколько | Сверка |
|---|---|---|
| `soundness/*` (8: `assert_static_unverified_warn`, `assume_trust_introduced_warn`, `int_arith_no_overflow_positive`, `loop_compound_assign_w2402`, `loop_cond_assign_w2402`, `loop_in_let_w2402`, `ovf_unbounded_panic_neg`, `recursive_no_decreases_warn` — все с `E_D78_MODULE_PATH_MISMATCH`) и `p270/f2_display_baseline` | 9 | одинаково красны на базе без правки CX9 (сверено в исходном прогоне) |
| `p1857_long_path_fs_ops` | 1 | известная (длина пути копии) |
| `cancel_token_vs_scope_exit_door` (фикстура слитой базы, CZ-серия) | 1 | одиночно 10 из 10 зелёная — красна только под нагрузкой полного прогона; не находка |
| `deadline_interrupts_lookup` (фикстура слитой базы, реестр 221.1 №2029) | 1 | одиночно 18 из 22 зелёная, 4 тайм-аута 63 с при load 21–34; с временно откатанной правкой CX9 — 10 из 12, 2 тайм-аута: та же частота, правка CX9 ни при чём. Не находка этой нити |

`m2211_2048_nested_pump_enclosing_fiber`, красная в полном прогоне на дереве до
слияния, здесь зелёна. «Одиннадцатая красная» прошлого прогона по имени не
восстановлена (журнал не сохранился); в этом прогоне кроме известных десяти
красны только две перечисленные выше, и обе одиночно проходят.
