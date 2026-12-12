# Охота по правилам ожидания: отложенная диспетчеризация под чужим замком

КЛЕТКА | sync_primitives.h | В2
КЛЕТКА | sync_primitives.h | В3
КЛЕТКА | sync_semaphore.h | В2
КЛЕТКА | sync_barrier.h | В2
КЛЕТКА | sync_condvar.h | В2
КЛЕТКА | sync_countdown_latch.h | В2
КЛЕТКА | sync_barrier.h | В5
КЛЕТКА | barrier_action_cancel_kind.nv | В5

Повод: задача CX4 перепридания Vela (приказ владельца 2026-12-08, база
`276f2de1a`). Ядро дало пару (`df59bb385`, `nova_sched.h`):
`nova_goready_deferred(co)` под чужим замком выигрывает пробуждение словом
`READY_DEFERRED`, без постановки в очередь; `nova_goready_dispatch_pending(co)`
сразу после отпирания диспетчеризует. Все будящие `sync_*.h` звали
`nova_goready(co)` ПОД замком примитива. Дерево до правки — `276f2de1a`;
промежуточный снимок работы нити — `97865f04f` (сделан не этой нитью: координатор
перенёс незакоммиченное дерево, ничего в нём не проверено).

## Находки

НАХОДКА | В2 | sync_primitives.h | dispatch-under-lock | Будящий под замком своего примитива диспетчеризовал разбужденного сразу: файбер возобновлялся на своём воркере и первым делом вставал на тот же замок (правило возврата ожидания читает очередь под замком) — воркер заперт, пока будящий держит замок. 33 выхода из критических секций пяти sync-заголовков; исправлено парой ядра, носители на Mutex и Semaphore.

НАХОДКА | В7 | fibers.h | waker-behind-last-send | Отправка в канал последним оператором тела `supervised`: принявший файбер не запускается никогда. База `276f2de1a` 10 из 10, дерево нити 10 из 10; `println` после `send` снимает (6 из 6). НЕ ИСПРАВЛЕНО: файлы других нитей.

## Свидетельство

Обе пробы запускаются из дерева:
`NOVA_REPO_ROOT=<корень> bash docs/dev/hunts/vela/probes/2026-12-09-cx4-deferred-dispatch/<проба>/cmd.sh`.
Все прогоны — `NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0` (режим GC: инкрементальный
выключен).

| Проба | Дерево `276f2de1a` (дефект жив) | Саботаж на исправленном | После исправления |
|---|---|---|---|
| `dispatch-under-lock` (Mutex) | не собирается: двери нет; порядок базы = саботаж | RED 16 из 16 | GREEN 12 из 12 |
| `dispatch-under-lock` (Semaphore) | то же | RED 16 из 16 | GREEN 12 из 12 |
| `dispatch-under-lock` через `cmd.sh` (оба, по 5) | — | RED 10 из 10 | 10 из 10 |
| `waker-behind-last-send` | виснет 10 из 10 | — | виснет 10 из 10 (НЕ ИСПРАВЛЕНО) |
| `waker-behind-last-send` + `println` после `send` | выходит 6 из 6 | — | — |

«RED» — строка `VIOLATION: the woken fiber ran under the lock that waked it`;
«виснет» — таймаут 15 с прямого запуска.

### Как устроен носитель и почему так

Порядок «отпереть, потом диспетчеризовать» живёт внутри одной функции рантайма
(`Mutex.unlock`, `Semaphore.release_n`): фикстуре не встать между двумя шагами.
Дверь точки 6 парка их не различает — она стоит на хвосте диспетчеризации, в
который входят оба порядка (проверено прогоном: носитель по образцу
`park_core_deferred_dispatch.nv` с дверью 6 зелёный и при саботаже — ложный
носитель, выброшен).

Дверь `wake_hold_door` (`sync_primitives.h`, только фикстуры) стоит в
критической секции будящего: сразу после будений, под замком, она удерживает
нить будящего до `wake_hold_door_release` (не дольше 10 с) и остаётся в
состоянии HELD, пока выход будящего из-под замка не завершён. Ожидающий отмечает
свой вход в возврат ожидания (`_nova_wake_hold_door_arrived` в
`nova_sync_wait_handoff` — до захвата замка примитива): отметка ставится, только
если дверь HELD. Читает контроллер через 300 мс удержания. Дверь срабатывает
только на реальное пробуждение (пакет не пуст).

Три схемы носителя до этой выброшены, все — по прогону: (1) «разбужденный не
прошёл `lock()`» — не видит дефекта: возобновлённый файбер стоит на замке
внутри `lock()`, до своего кода; (2) свидетели на воркере ожидающего —
размещение файберов по воркерам не следует порядку spawn, ложные RED в зелёном
(2 из 16) и пропуски в саботаже (7 из 16); (3) будящий — файбер, разбужаемый
каналом: примерно 12 % запусков висели на другой гонке (см. ниже).

## Список точек (файл, строка, чей замок)

Все выходы — макрос `NOVA_DWAKE_EXIT(res, dw, unlock)`: дверь удержания,
отпирание, диспетчеризация, закрытие двери. Строки — дерево этой нити после слияния с базой `67a6b0a4b` (на дереве
`060138d2a` сайты `sync_primitives.h` на 9 строк выше, `sync_barrier.h` ниже
`wait` —
на 14 и 17; сдвиг барьера — правка вида CANCEL действия, см. сведение).

| Файл | Строка | Функция | Замок |
|---|---|---|---|
| sync_primitives.h | 1177  | `nova_sync_wait_handoff` (отмена: unlink + retire) | замок примитива `h->mu` |
| sync_primitives.h | 1284  | `_nova_thread_wait_handoff` (дедлайн потока) | `h->mu` |
| sync_primitives.h | 1521  | `_nova_mutex_tlf_timer_cb` | `m->mu` |
| sync_primitives.h | 1743  | `Nova_Mutex_method_unlock` | `m->mu` |
| sync_primitives.h | 2002  | `Nova_RwLock_method_read_unlock` | `rw->mu` |
| sync_primitives.h | 2073  | `Nova_RwLock_method_write_for` (таймер не завёлся) | `rw->mu` |
| sync_primitives.h | 2105  | `Nova_RwLock_method_write_unlock` | `rw->mu` |
| sync_primitives.h | 2140  | `_nova_rwlock_tlf_timer_cb` | `rw->mu` |
| sync_primitives.h | 2358  | `Nova_ReentrantMutex_method_unlock` | `rm->mu` |
| sync_primitives.h | 2394  | `_nova_remutex_tlf_timer_cb` | `rm->mu` |
| sync_primitives.h | 2607  | `_nova_wg_release` | `wg->mu` |
| sync_primitives.h | 2810  | `Nova_Once_method_done` | `o->mu` |
| sync_primitives.h | 2981  | `Nova_Once_method_call_once` (финал тела) | `o->mu` |
| sync_primitives.h | 3175  | `Nova_OnceGuard_consume_abort` | `o->mu` |
| sync_primitives.h | 3552  | `_nova_park_registry_wake_node` | `_nova_park_reg_mu` |
| sync_primitives.h | 3563  | `_nova_park_registry_wake` | `_nova_park_reg_mu` |
| sync_barrier.h | 340  | `_nova_barrier_tlf_timer_cb` | `b->mu` |
| sync_barrier.h | 444  | `Nova_Barrier_method_wait` (последний пришедший) | `b->mu` |
| sync_barrier.h | 553  | `Nova_Barrier_method_wait_with_action` (действие сорвано) | `b->mu` |
| sync_barrier.h | 565  | `Nova_Barrier_method_wait_with_action` | `b->mu` |
| sync_barrier.h | 626  | `Nova_Barrier_method_wait_for` (последний пришедший) | `b->mu` |
| sync_barrier.h | 720  | `Nova_Barrier_method_reset` | `b->mu` |
| sync_condvar.h | 297  | `_nova_condvar_tlf_timer_cb` | `cv->mu` |
| sync_condvar.h | 697  | `Nova_Condvar_method_notify_one` | `cv->mu` |
| sync_condvar.h | 718  | `Nova_Condvar_method_notify_all` | `cv->mu` |
| sync_countdown_latch.h | 144  | `_nova_cdl_tlf_timer_cb` | `cdl->mu` |
| sync_countdown_latch.h | 179  | `_nova_cdl_wake_all` | `cdl->mu` |
| sync_semaphore.h | 265  | `Nova_Semaphore_method_release_n` | `s->mu` |
| sync_semaphore.h | 373, 382 | `Nova_Semaphore_method_acquire_for` (таймер не завёлся) | `s->mu` |
| sync_semaphore.h | 447  | `_nova_sem_tlf_timer_cb` | `s->mu` |

Остались `nova_goready` вне пары, оба вне замка примитива: дверь обхода
`_nova_wake_walk_door_wake_arming` (вызывается после отпирания и из release
двери) и дверь `mutex_wait_queued`: будящий там сразу паркуется, замок
отпирает сам парк, отдельного выхода нет — будение идёт через пару и
завершается до парка в прежнем порядке. Только фикстуры.

`nova_sched.h`, `fibers.h` не тронуты.

## Замер

Мьютекс, 200 000 захватов на два файбера (`NOVA_MAXPROCS=2`), 15 запусков,
медиана: до (заголовки `276f2de1a`) 1231 мс, после 1221 мс — в шуме
(распределение двугорбое: 3 запуска из 15 в каждой серии без соревнования,
54–115 мс).

## Приёмка

- адресный корпус `mutex`, `lock`, `rwlock_`, `once_`, `waitgroup`, `barrier`,
  `condvar`, `sema`, `countdown_latch`, `masked_cancel`, `stress`, `sync`,
  `wake_deferred` — 103 прохода, 0 провалов;
- `tsan_concurrency.sh` на 14 фикстурах (оба носителя, отмены и таймауты
  каждого тронутого примитива, `sync_wake_vs_park_stress`) — чисто;
- храповик `check-vela-wait-discipline`: счётчики не трогал — `nova_goready`
  под замком не входит ни в один его счётчик; ключей не понижал.

## Что этой охотой НЕ проверено

- Носители есть только на Mutex и Semaphore. Condvar (ожидающий перебирает
  мьютекс пользователя), Barrier (ожидающий перебирает `b->mu`), RwLock, Once,
  WaitGroup, CountDownLatch, реестр пробуждений — сайты переведены, доказаны
  адресным корпусом и TSan, но не своим RED→GREEN.
- Вторая находка — факт без чередования по строкам: где именно теряется
  побудка (канал, диспетчер `dispatch_ready` или переход тела `supervised`),
  не вскрывалось. Родственное наблюдение — задержка ≥ 9 с пробуждения файбера
  после `send` от другого файбера (~12 % запусков, исчезает при любом изменении
  тайминга) — гипотеза того же класса, носителя не дала.
- Цена: пара добавляет две CAS-пересылки слова состояния (`IDLE →
  READY_DEFERRED → IDLE`) на каждое пробуждение под замком; на замере мьютекса
  не видна, на wake-all (барьер на много сторон) не мерил.

## Сведение после слияния с базой `67a6b0a4b`

Нить оборвалась до итога; база влита вслепую. Аудит по строкам и прогон на
слитом дереве (HEAD `67a6b0a4b` плюс правка вида CANCEL действия барьера).
Ветку слил fast-forward (`060138d2a` уже предок базы, отдельного коммита
слияния не потребовалось, конфликтов нет). Все прогоны —
`NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0` (режим: GC без инкрементальности).

### Часть 1 — отложенная диспетчеризация: подтверждено

- 33 выхода `NOVA_DWAKE_EXIT` на месте — таблица выше, строки слитого дерева.
  `_nova_dwake_add` (`sync_primitives.h:970`) и `_nova_dwake_flush` (`:994`).
- Взаимодействие с CX9: в пяти `sync_*.h` статус `READY_DEFERRED` нигде не
  читается как «моя передача». Единственное чтение статуса в `_nova_dwake_add`
  убрано CX9: выигрыш — своя выборка `_nova_goready_elect` (`:975`), затем
  `IDLE → READY_DEFERRED` (`:976`). Остальные вхождения слова в моих файлах —
  комментарии (`sync_primitives.h:925, 930, 940, 943`).
- Носители и пробы:

| Что | Слитое дерево |
|---|---|
| `mutex_wake_deferred_dispatch`, `semaphore_wake_deferred_dispatch`, `park_core_deferred_dispatch` (раннер, по 3) | 3 из 3 каждый |
| проба `dispatch-under-lock` (`cmd.sh`, Mutex и Semaphore по 5) | 10 из 10; саботаж `sabotage-dispatch-now.patch` — RED 10 из 10, снят — 10 из 10 |
| CX9: `second-wake-under-door`, `no-second-wake`, `condvar-notify-twice` | 10 из 10 каждый |

### Находка слияния — вид выхода действия барьера (правило В5)

НАХОДКА | В5 | sync_barrier.h | barrier-action-cancel-kind | barrier-action-cancel-kind | после CZ3 ожидание в теле дитяти бросает CANCEL из места ожидания; действие `Barrier.wait_with_action` ловит бросок тем же `NOVA_TRY`, что и панику, и перевыбрасывает через `Nova_Fail_fail` | вид броска потерян, как у `Once` до правки CZ3: последний пришедший выходил из `wait_with_action` с Fail, а не с CANCEL — «`nova: unhandled Fail: scope cancelled`», код 101 | RED 5 из 5 → GREEN 5 из 5

Дерево до правки — база `67a6b0a4b`. Правка — `sync_barrier.h`,
`Nova_Barrier_method_wait_with_action`: поймав `NOVA_THROW_CANCEL`, действие
помнит причину и после разрыва раунда перевыбрасывает тем же CANCEL
(`nova_throw_cancel_reason`), как `Nova_Once_method_call_once`. Раунд рвётся
в обоих случаях: результат действия не публикуется. Носитель —
`spec_tests/conformance/standalone/barrier_action_cancel_kind.nv` (первый
ожидающий берёт `wait_for`, который на сорванном раунде возвращает `None`, а не
бросает; последнего пришедшего держит обычный Supervisor — Fail из его файбера
и есть нарушение). Проба и способ показать RED откатом правки —
`probes/2026-12-09-cx4-deferred-dispatch/barrier-action-cancel-kind/cmd.sh`. Носитель
CZ3 `barrier_action_cancelled_breaks_round` под `Supervisor = stop` вида не
различает — зелёный до и после. Группа `barrier` 11 из 11 в двух раундах,
`once_` 5 из 5.

Не сделано: `OnceCell`/`Lazy` (`emit_once_body`, `emit_c.rs`) — ведёт нить
кодогена.

### Часть 2 — цена освобождения без ожидающих: цель 34/43 нс НЕ достигнута

Порядок на слитом дереве — обмен (`sync.h`, `nova_park_mutex_unlock`), как
оставил CX8. Предложенный в дополнении к задаче вариант «прочитать число
ожидающих с acquire; никого — release-store; handoff только когда есть кого
будить» разобран и в дерево НЕ взят:

- **Одним словом** (счётчик спящих в самом слове замка) — проигран CX8:
  носитель `park_mutex_unlock_late_sleeper` красен 10 из 10.
- **Двумя словами** — новое слово `waiters`: спящий делает `waiters++`
  (seq_cst) и лишь затем обменивает слово замка; освобождение — release-store
  0, затем seq_cst-чтение `waiters`, wake, если ненулевой. Это вариант CX8
  «store + забор + счётчик» без забора. Цена — как у store: микробенч
  `probes/2026-12-09-cx4-deferred-dispatch/unlock-two-word` (неконкурирующие захват +
  освобождение, минимум по 200 раундов): обмен 8,5, store 5,9, два слова
  6,0 нс (машина была загружена; второй запуск, ниже, — тише). **Но он дыряв в модели памяти**, и носитель «ожидающий появился
  между чтением и store — пробуждение не потеряно» для него построить нельзя:

  | освобождающий | поздний спящий |
  |---|---|
  | store `v = 0` (release) | |
  | | `waiters++`; обмен `v` читает СТАРОЕ значение (запись ещё не видна): «занято» |
  | load `waiters` = 0 → wake не шлётся | `futex_wait` — спит |

  Release-store не упорядочен перед последующим чтением: на x86 запись стоит в
  буфере записей, пока чтение уже исполнилось; в модели C++ компилятор вправе
  переставить их так же. Door-парка (точка 7) этот порядок открыть не может:
  дверь до записи делает её видимой до появления спящего (не теряется), дверь
  после записи — тем более; потеря требует, чтобы запись была невидима И для
  обмена спящего, И для чужого чтения, а дверь на том же потоке буфер
  опорожняет. Носителя нет → правило «подтверждено = строки + прогон» не
  выполнено → вариант отклонён по разбору, а не принят по вере. Устраняет дыру
  либо seq_cst-запись освобождения (на x86 — тот же обмен), либо забор между
  записью и чтением (83 против 58 нс, CX8). Обмен остаётся.

Числа `wait_tail` со слитого дерева: проба `rework-perf/cmd.sh` (`wait_tail.nv`, 15 прогонов,
`taskset -c 0,2,4,6`; до удаления `nova-heavy-slot`, тогда под ним,
load не записан), медиана per-op: `mutex` 46,
`semaphore` 57, `mutex4` 13018, `semaphore4` 13231, `park` 6248, `spawn`
7420 нс. Микробенч тем же прогоном: обмен 7,9, store 5,8, два слова 5,9 нс.
Разница обмена и store — около 2 нс на захват с освобождением; цель 34/43
(цифры CX6 на другой нагрузке) этими средствами не достигается.

### Регрессия на слитом дереве

Группы, `wait_tail` и микробенч шли до удаления `nova-heavy-slot`, под ним;
load при них не записан. Остальное — напрямую.

- Адресные группы (`nova test spec_tests std --filter <группа>`, два раунда,
  `NOVA_CACHE=0 NOVA_GC_INCREMENTAL=0`): `mutex` 10, `lock` 24, `rwlock_` 6,
  `once_` 5, `waitgroup` 1, `barrier` 11, `condvar` 7, `sema` 8,
  `countdown_latch` 2, `masked_cancel` 21, `stress` 9, `cancel` 67, `park` 14,
  `wake` 14, `ready` 4, `sync` 5, `wake_deferred` 2 — 34 прогона, 420
  проходов, 0 провалов.
- `park_mutex_unlock_late_sleeper` (носитель CX8, `sync.h`): напрямую, мимо
  слота, 55 прогонов, 1 красный (первый; вывод той серии не сохранён), затем
  52 зелёных подряд; в группе `park` — зелёный в обоих раундах.
  Флейк под нагрузкой не исключён — носитель не мой, передаю CX8.
- TSan (`scripts/tools/tsan-smoke.sh`, по одной). Гейт `tsan_concurrency.sh`
  (до удаления слота, под ним): батарея по умолчанию — 28 фикстур подряд с 0
  отчётов, остановилась на `masked_cancel_lazy_force` («VIOLATION 2: the cleanup
  never finished», отказ теста, не отчёт TSan; фикстура CX2, красна под
  инструментацией и на базе). Остаток — напрямую, мимо слота, одним прогоном,
  load 16 на старте и 38 к концу:
  `park_core_deferred_dispatch`, `mutex_wake_deferred_dispatch`,
  `semaphore_wake_deferred_dispatch`, `sync_wake_vs_park_stress`,
  `barrier_action_cancel_kind`, `barrier_action_cancelled_breaks_round`,
  `park_mutex_unlock_late_sleeper`, `lazy_waiter_cancelled`,
  `once_stress_mn_4workers_slow` — 0 отчётов, каждая clean. Отказ теста без
  отчёта TSan — три, повторены по одной при load 22–24, та же строка:
  `masked_cancel_lazy_force` («VIOLATION 2: the cleanup never finished»),
  `oncecell_body_cancelled_poison`, `lazy_body_cancelled_poison` (пустой
  stdout). Без инструментации все три зелёные (раннер, по одному); с откатом
  правки барьера — та же краснота, к правке отношения не имеет. Гипотеза:
  краснота зависит от инструментирования (замедление TSan меняет
  чередование), без инструментария не воспроизводится; не гонялось на дереве
  базы без слияния. Фикстуры других нитей (CX2, CZ3/кодоген), не трогал.

Храповик `check-vela-wait-discipline` счётчиков не касался: правка одной
функции барьера не входит ни в один его счётчик.
