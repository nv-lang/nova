# Охота по правилам ожидания: отложенная диспетчеризация под чужим замком

КЛЕТКА | sync_primitives.h | В2
КЛЕТКА | sync_primitives.h | В3
КЛЕТКА | sync_semaphore.h | В2
КЛЕТКА | sync_barrier.h | В2
КЛЕТКА | sync_condvar.h | В2
КЛЕТКА | sync_countdown_latch.h | В2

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
`NOVA_REPO_ROOT=<корень> bash docs/dev/hunts/vela/probes/2026-12-09-deferred-wake/<проба>/cmd.sh`.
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
отпирание, диспетчеризация, закрытие двери. Строки — дерево этой нити.

| Файл | Строка | Функция | Замок |
|---|---|---|---|
| sync_primitives.h | 1168 | `nova_sync_wait_handoff` (отмена: unlink + retire) | замок примитива `h->mu` |
| sync_primitives.h | 1275 | `_nova_thread_wait_handoff` (дедлайн потока) | `h->mu` |
| sync_primitives.h | 1512 | `_nova_mutex_tlf_timer_cb` | `m->mu` |
| sync_primitives.h | 1734 | `Nova_Mutex_method_unlock` | `m->mu` |
| sync_primitives.h | 1993 | `Nova_RwLock_method_read_unlock` | `rw->mu` |
| sync_primitives.h | 2064 | `Nova_RwLock_method_write_for` (таймер не завёлся) | `rw->mu` |
| sync_primitives.h | 2096 | `Nova_RwLock_method_write_unlock` | `rw->mu` |
| sync_primitives.h | 2131 | `_nova_rwlock_tlf_timer_cb` | `rw->mu` |
| sync_primitives.h | 2349 | `Nova_ReentrantMutex_method_unlock` | `rm->mu` |
| sync_primitives.h | 2385 | `_nova_remutex_tlf_timer_cb` | `rm->mu` |
| sync_primitives.h | 2597 | `_nova_wg_release` | `wg->mu` |
| sync_primitives.h | 2800 | `Nova_Once_method_done` | `o->mu` |
| sync_primitives.h | 2959 | `Nova_Once_method_call_once` (финал тела) | `o->mu` |
| sync_primitives.h | 3151 | `Nova_OnceGuard_consume_abort` | `o->mu` |
| sync_primitives.h | 3520 | `_nova_park_registry_wake_node` | `_nova_park_reg_mu` |
| sync_primitives.h | 3531 | `_nova_park_registry_wake` | `_nova_park_reg_mu` |
| sync_barrier.h | 340 | `_nova_barrier_tlf_timer_cb` | `b->mu` |
| sync_barrier.h | 444 | `Nova_Barrier_method_wait` (последний пришедший) | `b->mu` |
| sync_barrier.h | 539 | `Nova_Barrier_method_wait_with_action` (действие сорвано) | `b->mu` |
| sync_barrier.h | 548 | `Nova_Barrier_method_wait_with_action` | `b->mu` |
| sync_barrier.h | 609 | `Nova_Barrier_method_wait_for` (последний пришедший) | `b->mu` |
| sync_barrier.h | 703 | `Nova_Barrier_method_reset` | `b->mu` |
| sync_condvar.h | 282 | `_nova_condvar_tlf_timer_cb` | `cv->mu` |
| sync_condvar.h | 666 | `Nova_Condvar_method_notify_one` | `cv->mu` |
| sync_condvar.h | 687 | `Nova_Condvar_method_notify_all` | `cv->mu` |
| sync_countdown_latch.h | 144 | `_nova_cdl_tlf_timer_cb` | `cdl->mu` |
| sync_countdown_latch.h | 179 | `_nova_cdl_wake_all` | `cdl->mu` |
| sync_semaphore.h | 265 | `Nova_Semaphore_method_release_n` | `s->mu` |
| sync_semaphore.h | 373, 382 | `Nova_Semaphore_method_acquire_for` (таймер не завёлся) | `s->mu` |
| sync_semaphore.h | 447 | `_nova_sem_tlf_timer_cb` | `s->mu` |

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
  `wake_deferred` — 113 проходов, 0 провалов;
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
