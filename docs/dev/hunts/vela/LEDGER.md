<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# Леджер охот трека vela

Карта прошедших охот на РАЗРАБОТКИ M:N-рантайма Vela: по строке на свёрнутый
отчёт. Правила те же, что у треков novac и oracle; метка в реестре —
`НАЙДЕНО ОХОТНИКОМ <дата> (vela)`. Формат строки и правила свёртки — дом
`scripts/guards/check-hunter-fold.sh` (шапка).

Заведён 2026-12-08 по слову владельца: «храповик-страж с базой и селфтестом —
я еще предлагаю добавить охотника на приемку». Храповик
`check-vela-wait-discipline.sh` судит ЧИСЛО сайтов; охотник судит их СМЫСЛ:
приёмка разработки Vela — это охота по клетке, а не чтение диффа.

## Поверхность

`compiler-codegen/nova_rt/*.{c,h}` без третьих сторон (`libuv/`, `minicoro.h`)
плюс пользовательская поверхность конкурентности `std/src/concurrency/*.nv`
без `_test.nv`. Часы долга — `check-hunter-debt.sh`, бюджет — в
`hunter-debt.baseline` (ключ `budget_vela`).

## Классы клетки: восемь правил ожидания

Ось класса — не К1–К7 общего охотника, а восемь правил конвенции
[`mn-coding-conventions.md` §16](../../mn-coding-conventions.md). Охота по
клетке `<модуль> | В<n>` спрашивает ровно одно: «на этой поверхности можно ли
записать состояние, нарушающее правило <n>?» Ответ «да» без пробы не находка.

| Класс | Правило |
|---|---|
| В1 | У файбера одна клетка состояния: одна очередь, один поток или одна очередь ожидания |
| В2 | Спишь через одну функцию парковки; будят по указателю на файбер |
| В3 | Замок отпирает тот, кто запер, и сразу — в той же функции парковки |
| В4 | Никакого вращения без предела: ограничился — паркуйся |
| В5 | Отмена — флаг; ожидающий сам снимает себя с очереди и откатывает эффект входа |
| В6 | У ожидания один исход; его записывает одна сторона под одним замком |
| В7 | Воркер засыпает по правилу: объявил, перечитал, уснул; издатель зовёт одно «разбуди» |
| В8 | Остановка — состояние: после закрытия ничего не принимается, каждый файбер учтён |

## Ось модулей

Стабильный список файлов поверхности (не рукописная копия `ls`: файлы Vela
переименовываются редко, а клетка должна иметь имя между охотами):
`fibers.h`, `nova_sched.h`, `runtime.c`, `runq.h`, `driver.c`, `fiber_arena.c`,
`sync.h`, `sync_primitives.h`, `sync_condvar.h`, `sync_barrier.h`,
`sync_semaphore.h`, `sync_countdown_latch.h`, `channels.h`, `eventloop.c`,
`nvchan.nv`, `supervisor.nv`, `cancellation.nv`.

Сетки-храповика покрытия у трека НЕТ (как у guards): `check-hunter-coverage.py`
судит только novac. Заведение сетки по этим осям — отдельное решение, после
первых охот.

## Как охотиться

Агент — `.claude/agents/defect-hunter.md`, раздел «Охота на Vela». Находка —
чередование по строкам кода ПЛЮС прогон пробы на дереве, где дефект жив: проба
виснет или печатает нарушение. Исправление — не часть охоты: найденное идёт
в реестр 221.1 отдельной записью, проба остаётся как свидетельство.
СВЁРНУТО | 2026-12-08-rk-core | nova_sched.h | В1 | находок 0 | —
СВЁРНУТО | 2026-12-08-rk-core | nova_sched.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-rk-core | nova_sched.h | В5 | находок 0 | —
СВЁРНУТО | 2026-12-08-rk-core | fibers.h | В1 | находок 0 | —
СВЁРНУТО | 2026-12-08-rk-core | fibers.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-rk-core | fibers.h | В5 | находок 0 | —
СВЁРНУТО | 2026-12-08-idledump-timer | fibers.h | В8 | находок 1 | №2243
СВЁРНУТО | 2026-12-08-idledump-timer | runtime.c | В8 | находок 0 | —
СВЁРНУТО | 2026-12-08-park-core | nova_sched.h | В2 | находок 1 | №2244
СВЁРНУТО | 2026-12-08-park-core | fibers.h | В5 | находок 0 | —
СВЁРНУТО | 2026-12-08-park-core | sync_primitives.h | В6 | находок 1 | №2245
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_barrier.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_barrier.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_barrier.h | В6 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_condvar.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_condvar.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_condvar.h | В6 | находок 2 | №2246
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_countdown_latch.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_countdown_latch.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_countdown_latch.h | В6 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_semaphore.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_semaphore.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs2-wait-nodes | sync_semaphore.h | В6 | находок 0 | —
СВЁРНУТО | 2026-12-09-tl-park-unlock-tls-slot | nova_sched.h | В3 | находок 0 | —
СВЁРНУТО | 2026-12-09-tl-park-unlock-tls-slot | fibers.h | В3 | находок 0 | —
СВЁРНУТО | 2026-12-09-tl-park-unlock-tls-slot | effects.c | — | находок 0 | —

Однократная остановка MPMC из проверки TLS остаётся открытым наблюдением в 221.1. Свёртка сохраняет проверку TLS и её пробы в истории Git.
СВЁРНУТО | 2026-12-09-cz1-spawn-ctx-mirror | compiler-codegen/src/codegen/emit_c.rs | В1 | находок 1 | №2252
СВЁРНУТО | 2026-12-09-cz1-spawn-ctx-mirror | compiler-codegen/src/codegen/emit_c/emit_detach.rs | В1 | находок 0 | —
СВЁРНУТО | 2026-12-11-x5b-detach-capture | emit_c/detach_eager.rs | — | находок 1 | №2253
СВЁРНУТО | 2026-12-09-cg-supervised-tail-and-once | emit_c.rs | В6 | находок 2 | №2254
СВЁРНУТО | 2026-12-08-cancel-vs-scope-exit | fibers.h | В5 | находок 2 | №2256,№2257
СВЁРНУТО | 2026-12-08-cancel-vs-scope-exit | runtime.c | В5 | находок 0 | —
СВЁРНУТО | 2026-12-08-cancel-vs-scope-exit | sync_primitives.h | В6 | находок 0 | —
СВЁРНУТО | 2026-12-08-io-wait-node | net.c | В2 | находок 8 | №2258
СВЁРНУТО | 2026-12-08-io-wait-node | net.c | В7 | находок 0 | —
СВЁРНУТО | 2026-12-08-io-wait-node | process.c | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-io-wait-node | process.c | В7 | находок 0 | —
СВЁРНУТО | 2026-12-08-io-wait-node | driver.c | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-io-wait-node | driver.c | В7 | находок 0 | —
СВЁРНУТО | 2026-12-08-io-wait-node | fs.c | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-io-wait-node | channels.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-io-wait-node | channels.h | В5 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs1-wait-rules | sync_primitives.h | В2 | находок 5 | №2259
СВЁРНУТО | 2026-12-08-rs1-wait-rules | sync_primitives.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs1-wait-rules | sync_primitives.h | В6 | находок 0 | —
СВЁРНУТО | 2026-12-08-rs1-wait-rules | sync.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-08-wb-nested-join | runtime.c | В1 | находок 2 | №2260
СВЁРНУТО | 2026-12-08-wb-nested-join | runtime.c | В7 | находок 0 | —
СВЁРНУТО | 2026-12-08-wb-nested-join | nova_sched.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-09-io-cancel-flag | fs.c | В5 | находок 3 | №2261
СВЁРНУТО | 2026-12-09-io-cancel-flag | fs.c | В6 | находок 0 | —
СВЁРНУТО | 2026-12-09-io-cancel-flag | process.c | В5 | находок 0 | —
СВЁРНУТО | 2026-12-09-io-cancel-flag | process.c | В6 | находок 0 | —
СВЁРНУТО | 2026-12-09-io-cancel-flag | net.c | В5 | находок 0 | —
СВЁРНУТО | 2026-12-09-io-cancel-flag | net.c | В6 | находок 0 | —
СВЁРНУТО | 2026-12-09-io-cancel-flag | driver.c | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-wait-rules | sync_primitives.h | В5 | находок 4 | №2262,№2263,№2264
СВЁРНУТО | 2026-12-08-wait-rules | sync_primitives.h | В6 | находок 0 | —
СВЁРНУТО | 2026-12-08-wait-rules | sync_barrier.h | В5 | находок 0 | —
СВЁРНУТО | 2026-12-08-wait-rules | sync_barrier.h | В6 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx1-codegen-once | compiler-codegen/src/codegen/emit_c.rs | В2 | находок 6 | №2265,№2266,№2267
СВЁРНУТО | 2026-12-09-cx1-codegen-once | compiler-codegen/src/codegen/emit_c.rs | В3 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx1-codegen-once | compiler-codegen/src/codegen/emit_c.rs | В4 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx1-codegen-once | compiler-codegen/src/codegen/emit_c.rs | В5 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx1-codegen-once | compiler-codegen/src/codegen/emit_c.rs | В6 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx1-codegen-once | scripts/guards/check-vela-wait-discipline.sh | В2 | находок 0 | —
СВЁРНУТО | 2026-12-09-windows | sync.h | В4 | находок 4 | №2268,№2269,№2270,№2271
СВЁРНУТО | 2026-12-09-windows | sync_condvar.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-09-windows | sync_primitives.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-09-windows | nova_sched.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-09-windows | fibers.h | В8 | находок 0 | —
СВЁРНУТО | 2026-12-08-nvchan-overflow-count | nvchan.nv | В4 | находок 1 | №2272
СВЁРНУТО | 2026-12-08-nvchan-overflow-count | nvchan.nv | В5 | находок 0 | —
СВЁРНУТО | 2026-12-08-nvchan-overflow-count | nvchan.nv | В7 | находок 0 | —
СВЁРНУТО | 2026-12-09-rework-perf | sync.h | В4 | находок 1 | №2273
СВЁРНУТО | 2026-12-09-rework-perf | sync_primitives.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-11-x1-evloop-close-uaf | process.c | В8 | находок 3 | №2274,№2275,№2276
СВЁРНУТО | 2026-12-11-x1-evloop-close-uaf | eventloop.c | В8 | находок 0 | —
СВЁРНУТО | 2026-12-11-x5-supervised-detach-d323-bench | emit_detach.rs | В8 | находок 2 | №2277,№2278
СВЁРНУТО | 2026-12-11-x5-supervised-detach-d323-bench | sync.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-08-rr-runtime-c | runtime.c | В7 | находок 4 | №2279,№2280,№2281,№2240
СВЁРНУТО | 2026-12-08-rr-runtime-c | runtime.c | В8 | находок 0 | —
СВЁРНУТО | 2026-12-08-rr-runtime-c | runtime.c | В2 | находок 0 | —
СВЁРНУТО | 2026-12-08-rr-runtime-c | runtime.c | В4 | находок 0 | —
СВЁРНУТО | 2026-12-08-shutdown | runtime.c | В8 | находок 3 | №2282,№2283
СВЁРНУТО | 2026-12-09-cx9-deferred-dispatch | sync_primitives.h | В1 | находок 2 | №2284
СВЁРНУТО | 2026-12-09-cx9-deferred-dispatch | sync_primitives.h | В3 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx9-deferred-dispatch | park_core_deferred_dispatch.nv | В3 | находок 0 | —

Третье наблюдение отчёта shutdown, позднее пробуждение после остановки, разобрано в записи 2279 по углублённой пробе rr-runtime-c. Отчёт и исходная проба сохранены в истории Git.
СВЁРНУТО | 2026-12-09-cx4-deferred-dispatch | sync_primitives.h | В2 | находок 3 | №2285
СВЁРНУТО | 2026-12-09-cx4-deferred-dispatch | sync_primitives.h | В3 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx4-deferred-dispatch | sync_semaphore.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx4-deferred-dispatch | sync_barrier.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx4-deferred-dispatch | sync_condvar.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx4-deferred-dispatch | sync_countdown_latch.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx4-deferred-dispatch | sync_barrier.h | В5 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx4-deferred-dispatch | barrier_action_cancel_kind.nv | В5 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx7-exit-detach | runtime.c | В5 | находок 4 | №2286
СВЁРНУТО | 2026-12-09-cx7-exit-detach | runtime.c | В8 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx8-fibers-unlock-cost | fibers.h | В2 | находок 3 | №2287
СВЁРНУТО | 2026-12-09-cx8-fibers-unlock-cost | fibers.h | В7 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx8-fibers-unlock-cost | nova_sched.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx8-fibers-unlock-cost | runtime.c | В7 | находок 0 | —
СВЁРНУТО | 2026-12-09-cx8-fibers-unlock-cost | sync.h | В2 | находок 0 | —

CX4 и CX8 также фиксируют хвостовую отправку supervised из записи 2254. CX4 сохраняет наблюдение об отмене действия Barrier в исходном отчёте. CX8 фиксирует стоимость варианта store рядом с механизмом позднего спящего; отдельные замеры разобраны в записи 2273. CX7 сохраняет ограничения пути exit(), диагностики и очереди ещё не запущенных detach в исходном отчёте. Эти наблюдения не закрывают №2191.
СВЁРНУТО | 2026-12-08-channels | channels.h | В5 | находок 6 | №2288
СВЁРНУТО | 2026-12-08-channels | channels.h | В6 | находок 0 | —
СВЁРНУТО | 2026-12-08-nvchan | nvchan.nv | В2 | находок 5 | №2289,№2290
СВЁРНУТО | 2026-12-08-nvchan | nvchan.nv | В5 | находок 0 | —
СВЁРНУТО | 2026-12-08-nvchan | nvchan.nv | В6 | находок 0 | —
СВЁРНУТО | 2026-12-08-select-lone-arm | channels.h | В6 | находок 5 | №2291
СВЁРНУТО | 2026-12-08-sync-primitives | sync_primitives.h | В5 | находок 4 | №2292,№2293,№2294
СВЁРНУТО | 2026-12-08-sync-primitives | sync_primitives.h | В6 | находок 0 | —
СВЁРНУТО | 2026-12-08-sync-primitives | sync_condvar.h | В5 | находок 0 | —
СВЁРНУТО | 2026-12-08-sync-primitives | sync_semaphore.h | В5 | находок 0 | —
СВЁРНУТО | 2026-12-08-sync-primitives | sync_barrier.h | В6 | находок 0 | —
СВЁРНУТО | 2026-12-09-cz2-v7-guard | driver.c | В7 | находок 5 | №2295
СВЁРНУТО | 2026-12-09-cz2-v7-guard | runtime.c | В7 | находок 0 | —
СВЁРНУТО | 2026-12-09-cz2-v7-guard | process.c | В7 | находок 0 | —
СВЁРНУТО | 2026-12-09-cz2-v7-guard | emit_c.rs | В1 | находок 0 | —
СВЁРНУТО | 2026-12-09-cz2-v7-guard | emit_c.rs | В2 | находок 0 | —
СВЁРНУТО | 2026-12-09-cz2-v7-guard | emit_c.rs | В3 | находок 0 | —
СВЁРНУТО | 2026-12-09-cz2-v7-guard | emit_c.rs | В4 | находок 0 | —
СВЁРНУТО | 2026-12-09-cz2-v7-guard | emit_c.rs | В7 | находок 0 | —
СВЁРНУТО | 2026-12-11-x3-cas-fast-path | sync_primitives.h | В2 | находок 3 | №2296
СВЁРНУТО | 2026-12-11-x3-cas-fast-path | sync_primitives.h | В3 | находок 0 | —
СВЁРНУТО | 2026-12-11-x3-cas-fast-path | sync_primitives.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-11-x3-cas-fast-path | sync_semaphore.h | В3 | находок 0 | —
СВЁРНУТО | 2026-12-11-x3-cas-fast-path | sync_semaphore.h | В4 | находок 0 | —
СВЁРНУТО | 2026-12-11-x3-cas-fast-path | sync.h | В2 | находок 0 | —
СВЁРНУТО | 2026-12-11-x3-cas-fast-path | bench/m_n/wait_primitives.nv | В4 | находок 0 | —
СВЁРНУТО | 2026-12-11-x3-cas-fast-path | sync_primitives.h | В1 | находок 0 | —
СВЁРНУТО | 2026-12-11-x3-cas-fast-path | sync_semaphore.h | В1 | находок 0 | —
СВЁРНУТО | 2026-12-11-x6-test-infra | nova-cli/src/main.rs | В8 | находок 3 | №2090
СВЁРНУТО | 2026-12-11-x6-test-infra | scripts/guards | В8 | находок 0 | —

Повторные наблюдения: закрытие всех ветвей nvchan см. в записи 2288; одна ветвь в отчёте channels уточнена в 2291; отмена действия Barrier из CX4 относится к 2293; хвост supervised в CZ2 относится к 2254. X3 сохраняет замеры FIFO и слова состояния; X6 сохраняет различие запуска Python-стража через sh и легальной фикстуры без маркера. Отчёты и команды доступны в истории Git.

Отчёт и пробы D92 в 423e72f8e, исправление в 4c44df306. После отмены код не продолжился во всех 40 проверках. При штатном событии продолжился в 10 из 10.

СВЁРНУТО | 2026-12-17-d92-request-wait-cancel | eventloop.c | В4 | находок 2 | №2454,№2455
СВЁРНУТО | 2026-12-17-d92-request-wait-cancel | eventloop.c | В7 | находок 0 | —
СВЁРНУТО | 2026-12-17-d92-request-wait-cancel | eventloop.c | В5 | находок 0 | —
СВЁРНУТО | 2026-12-17-d92-request-wait-cancel | eventloop.c | В2 | находок 0 | —
