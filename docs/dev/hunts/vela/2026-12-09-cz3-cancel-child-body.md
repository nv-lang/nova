# Отмена — флаг до конца: ожидание дитяти отменённой области выходит из тела броском (правило В5)

КЛЕТКА | fibers.h | В5
КЛЕТКА | nova_sched.h | В5
КЛЕТКА | sync_primitives.h | В5
КЛЕТКА | sync_barrier.h | В5
КЛЕТКА | emit_c.rs | В5

Повод: переделка Vela под восемь правил ожидания (приказ владельца
2026-12-08), нить CZ3, задача «правило V5 до конца: код после прерванного
ожидания не исполняется». Дерево до правок — база `c91995c1c`. Норма —
`docs/dev/mn-coding-conventions.md` §16.1 (решение владельца 2026-12-08):
код после прерванного ожидания не исполняется, ожидание выходит из тела;
`Once` при отмене тела отравлен.

## Находки

НАХОДКА | В5 | fibers.h | cancel-child-body-exits | cancel-child-body-exits | отмена области ставит флаг; сон дитяти на входе и на выходе находит его | сон по №2146 оставлял заметку и возвращался; заметку читает только кадр-владелец прерванного блока (`NOVA_DIRECT_AFTER`), вложенные кадры проверки не получают | дитя бежало дальше сна: 100000 снов по 1 с пролетали, `ran past: true`, 5 из 5

НАХОДКА | В5 | nova_sched.h | cancel-child-waits-leave-body | cancel-child-waits-leave-body | ожидания `net.c`/`fs.c` после своей операции зовут `nova_sched_note_set` | та же заметка без читателя в теле дитяти | дитя бежало дальше `TcpListener.accept` своего слушателя, 5 из 5

НАХОДКА | В5 | sync_primitives.h | once-body-cancel-kind | once-body-cancel-kind | `Once.call_once` ловит тело в `NOVA_TRY` и перевыбрасывает всё через `Nova_Fail_fail` | сон дитяти стал броском CANCEL (следствие первой находки), вид броска потерян | `nova: unhandled Fail: scope cancelled`, код 101, 5 из 5 — блокировало бросок из сна

НАХОДКА | В5 | sync_barrier.h | barrier-action-cancel-kind | barrier-action-cancel-kind | действие `Barrier.wait_with_action` ловится тем же `NOVA_TRY` и переводится в `Fail` | вид броска CANCEL потерян, как у `Once` | НЕ ИСПРАВЛЕНО (вне территории нити): под обычным Supervisor «scope cancelled» выходит как Fail. Носитель не принят.

НАХОДКА | В5 | emit_c.rs | oncecell-body-cancel-kind | oncecell-body-cancel-kind | `emit_once_body` ловит тело `OnceCell.get_or_init` / `Lazy.force` в `NOVA_TRY` и перевыбрасывает через `Nova_Fail_fail` | вид броска CANCEL потерян — тот же класс, что у `Once`, но шаблон эмитит кодоген | `oncecell_body_cancelled_poison`, `lazy_body_cancelled_poison`: «unhandled Fail: scope cancelled». НЕ ИСПРАВЛЕНО: `emit_c.rs` вне территории нити; готовая правка — в реестре

НАХОДКА | V5 | net.c | cancel-child-io-fs-waits | cancel-child-io-fs-waits | ожидания `net.c`/`fs.c` после своей операции зовут `nova_sched_note_set` | та же заметка без читателя в теле дитяти, роды ожиданий вне первой пробы: `TcpStream.read`, `write_all` при молчащем пире, `UdpSocket.recv_from`, `File.open` FIFO без писателя | на откате патча все четыре плеча печатают VIOLATION, 5 из 5; с правкой GREEN 5 из 5 (фикстура `cancel_child_io_fs_waits_leave_body`)

НАХОДКА | V1 | runtime.c | cancel-after-walk-interrupts-waits | cancel_after_walk_interrupts_waits | слот воркера пишет одна сторона под `slot_lock` (`fibers.h:1330`, `1401`) | обход отмены читает `w->scope.fibers[j]` (`runtime.c:3077`) без этого замка, под замком токена отменяющего | TSan: 12, 12, 12 отчётов в трёх прогонах; реестр, запись «Обход отмены читает таблицу слотов воркера…», вне территории нити — НЕ ИСПРАВЛЕНО

НАХОДКА | V6 | fibers.h | cancel-after-walk-interrupts-waits | cancel_after_walk_interrupts_waits | исход пишет одна сторона в одном порядке | `nova_fiber_report_atomic_kinded`: указатель публикуется CAS-ом, поля вида и причины — обычными записями после (`fibers.h:3154`), читатель берёт вид обычным чтением (`fibers.h:3168`) | TSan: 7, 6, 7 отчётов в трёх прогонах — НЕ ИСПРАВЛЕНО

НАХОДКА | V2 | driver.c | cancel-after-walk-interrupts-waits | cancel_after_walk_interrupts_waits | будят по указателю, принадлежащему живому файберу | `_nova_driver_sleep_close_cb` (`driver.c:818`) будит `expected_co`, чья память уже обнуляется `mco_init` нового файбера (`minicoro.h:1726`) | TSan: по 1 отчёту в каждом из трёх прогонов, кандидат в use-after-free — НЕ ИСПРАВЛЕНО

## Что сделано

Одно место доставки — `nova_sched_wait_cancelled(cancel_scope)` в
`nova_sched.h`; решает КТО ждёт, а не стек вызовов:

- файбер, владеющий отменённым блоком (прямой wait, в том числе через вызовы):
  заметка — кадр-владелец доставляет CANCEL после своего вызова, слой доезжает
  свой протокол (№2146 / D442; `r2146_layer_cleanup_before_delivery` зелёный);
- прочий файбер — дитя блока: БРОСОК CANCEL с причиной области прямо из
  ожидания (Kotlin, Java);
- под маской (D188 R3): броска нет, очистка доезжает, заметка остаётся,
  следующая безмасочная точка приостановки бросает.

Зовут его: оба сна в `fibers.h` (на входе, на входе по латчу, на выходе —
`_nova_sleep_via_driver`, `_nova_sleep_via_libuv`) и `nova_sched_note_set`
(`net.c`, `fs.c` не тронуты). `Nova_Once_method_call_once`: поймав
`NOVA_THROW_CANCEL`, ставит POISONED, будит ожидающих и перевыбрасывает тем же
CANCEL с причиной. Новые функции: `nova_sched_wait_in_owner`,
`nova_sched_wait_cancelled`, `nova_sched_fiber_cancelled_scope`; изменённые:
`nova_sched_note_set`, `_nova_sleep_via_driver`, `_nova_sleep_via_libuv`,
`Nova_Once_method_call_once`.

**Расхождение уровней (не разрешал):** §16.1 («код после прерванного ожидания
не исполняется») против D442 с поправкой 2026-11-29 и носителя
`r2146_layer_cleanup_before_delivery` (слой доезжает протокол: `after_wait`
равен 1, то есть код после ожидания ВНУТРИ слоя исполняется). Граница
проведена по файберу-владельцу: у владельца остаётся D442, у дитяти — §16.1.
Нужно слово владельца, относится ли §16.1 и к прямому ожиданию через вызов.

## Свидетельство

Пробы: `NOVA_REPO_ROOT=<корень> bash docs/dev/hunts/vela/probes/2026-12-09-cz3-cancel-child-body/cmd.sh`.
Все прогоны с `NOVA_GC_INCREMENTAL=0` (режим: GC без инкрементальности) и
`NOVA_CACHE=0`, по 5 запусков. «До» — патч откачен `git apply -R` на том же
дереве.

| Носитель | До (база `c91995c1c`) | Только бросок из сна | С правкой |
|---|---|---|---|
| `cancel_sleep_child_body_exits` | RED 5 из 5 | GREEN 5 из 5 | GREEN 5 из 5 |
| `cancel_child_waits_leave_body` (recv, Mutex.lock, accept) | RED 5 из 5 (плечо accept) | GREEN 5 из 5 | GREEN 5 из 5 |
| `cancel_after_walk_interrupts_waits` (+ плечо сна) | RED 5 из 5 | GREEN 5 из 5 | GREEN 5 из 5 |
| `once_call_once_body_cancelled` | GREEN 5 из 5 (заметка) | RED 5 из 5 (код 101) | GREEN 5 из 5 |
| `masked_cancel_sleep` (новая, норма под маской) | GREEN 5 из 5 | GREEN 5 из 5 | GREEN 5 из 5 |
| проба `cancel-after-walk-sleep` (cx2) | держится 1 из 5 | 5 из 5 | 5 из 5 |
| `oncecell_body_cancelled_poison`, `lazy_body_cancelled_poison` | GREEN (заметка) | RED: «unhandled Fail: scope cancelled» | RED — не исправлено, нужен `emit_c.rs` |
| проба `barrier-action-cancel-kind` | «unhandled Fail» без «scope cancelled» | «scope cancelled» как Fail | то же — не исправлено |

`masked_cancel_sleep` зелёная на обоих деревьях: носитель нормы под маской,
не дефекта.

Регрессия группами (`nova test spec_tests --filter <группа>`, то же дерево,
`NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0`): `masked_cancel` 21, `sleep` 10,
`timeout` 12, `supervised` 6, `detach` 13, `m2211_` 32, `barrier` 10,
`r2146` 1 — все зелёные; `once_` 5 из 5; `lazy` 5, красна 1 (та, что в
реестре); `oncecell` 3, красна 1 (та же запись); `nested` 27, TIMEOUT 1 —
`m2211_2048_nested_pump_enclosing_fiber` под нагрузкой группы (35 фикстур
параллельно), одиночным прогоном зелёная на обоих деревьях; `cancel` 60,
красны 3 — две из реестра и `mutex_cancel_mask_handoff` (один раз под
нагрузкой; напрямую без раннера красна 10 из 10 И на базе, и с правкой —
от правки не зависит, в `masked_cancel` зелёная).

Детектор гонок (`scripts/tools/tsan-smoke.sh`, по одному прогону):
`cancel_sleep_child_body_exits`, `cancel_child_waits_leave_body`,
`masked_cancel_sleep`, `once_call_once_body_cancelled`,
`r2146_layer_cleanup_before_delivery` — clean, 0 отчётов.
`cancel_after_walk_interrupts_waits` (в батарею стража не входит): отчёты
есть на обоих деревьях — база 8, с правкой 7, 14 и 16 в трёх прогонах. Класс
один и тот же: `mco_create`/`nova_runtime_spawn_into` против
`nova_runtime_cancel_worker_fibers`/`nova_scope_cancel_request` — спавн,
гоняющий отмену своей области (в реестре «cancel racing the scope's exit»);
в изменённых функциях (`nova_sched.h:1141–1200`, `fibers.h:5550–6030`,
`Nova_Once_method_call_once`) кадров нет. Число растёт с числом детей,
спавнящихся в отменяемую область (в плече сна их пять против четырёх). Гипотеза,
не доказано: новых сайтов нет — доказано сравнением верхних кадров.

## Не сделано

- `oncecell_body_cancelled_poison`, `lazy_body_cancelled_poison` — красны с
  этой правкой до поры: шаблон `emit_once_body` (`emit_c.rs`) вне территории
  нити. Правка описана в реестре (запись «Тело `OnceCell.get_or_init` /
  `Lazy.force`…»).
- Действие барьера — `sync_barrier.h`, вне территории; носитель под обычным
  Supervisor не принят.
- `read`/`write`/`recv_from`/`fs` в теле дитяти идут через ту же
  `nova_sched_note_set`, отдельными фикстурами не покрыты.

## Добор 2026-12-09 (слитое дерево `67a6b0a4b`)

- Покрытие: фикстура `cancel_child_io_fs_waits_leave_body` — `read`,
  `write_all`, `recv_from`, FIFO-open в теле дитяти. Откат патча: RED 5 из 5,
  с правкой GREEN 5 из 5 (`NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0`). Строка
  раннера обрезает вывод: в ней видно два нарушения, полный вывод собранного
  бинарника на откате — четыре, по одному на каждое плечо.
- `OnceCell`/`Lazy`: правка шаблона пришла в базу от нити кодогена
  (`3b7265751`), не от CZ3. На слитом дереве `oncecell_body_cancelled_poison`
  и `lazy_body_cancelled_poison` — PASS по 5 из 5. Запись в реестре
  переписана под это; пункт «Не сделано» выше устарел.
- TSan на `cancel_after_walk_interrupts_waits`: три прогона — 18, 17, 17
  отчётов, все на трёх сайтах (строки — в таблице находок и в реестре). Ни
  один не в функциях, изменённых CZ3. Формулировка «класс один: спавн против
  отмены области» выше была неточной: верхние кадры относятся к трём разным
  сайтам. В батарею стража `scripts/guards/tsan_concurrency.sh` фикстуру НЕ
  ставить (она идёт в CI, `nova-tsan.yml`; решение координатора
  2026-12-09). Готовая строка для батареи, когда три сайта будут починены,
  в список `set --` после `sync_wake_vs_park_stress.nv`:

      $S/cancel_after_walk_interrupts_waits.nv \
- Гонки в массиве слотов: `cancel_` на слитом дереве 55 зелёных, 0 красных
  в четырёх прогонах из пяти; в пятом раннер упал на внешнюю причину —
  каталог `/tmp/nova_tests-*` исчез посреди прогона («No such file or
  directory» у записи сгенерированного C и у запуска бинарника), не дефект
  фикстур.

- `std` (слитое дерево, напрямую, мимо слота, load 18–36): 10 прогонов — 7
  зелёных по 87/0 и 3 RUN-FAIL сливного CU `d324_os_env_args_cwd_test`
  (`uv_close: Assertion '0' failed` на выходе). Всего с правкой 5 отказов в
  30 завершённых прогонах; с откатом патча CZ3 — 1 в 32, в том числе в
  чередовании A/B по одной нагрузке (пара 11, откат, load 27). От CZ3 не
  зависит; сайт и числа — в реестре, запись «На выходе программы обход цикла
  закрывает память запроса процесса…». Механизм — гипотеза. Побочная
  находка: 12 из 35+24 прогонов набора упали по внешней причине — каталог
  раннера `/tmp/nova_tests-*` исчезает посреди прогона и отказ линковщика
  под нагрузкой.
