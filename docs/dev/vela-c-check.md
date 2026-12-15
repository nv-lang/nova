# Вела. Автономная проверка C для плана 224.1

В 0.1.16 готовим выделение, перенос кода запланирован на 0.1.17.
База Nova `8f83020ad56fa405d605988d9989f2e1e8e2ddc2`, Selectel, Linux x86_64,
GCC 13.3.0, системные libgc-dev 8.2.6 и libuv1-dev 1.48.0.

## Границы проверки

* `test_fibers_deep.c` напрямую вызывает minicoro и `nova_fiber_run`.
  Проверяет отдельный стек, сохранность данных при yield/resume, чередование
  корутин, состояния и учёт аллокации внутри корутины.
* `test_nvchan_pool.c` проверяет промах пула и возврат объекта вне корутины.
  Ещё он вызывает `nova_gc_init` и проверяет регистрацию приёма и отправки
  в `channels.h`, включая тип, поколение, резервирование, откат и публикацию.
  Комментарий в начале файла описывает лишь часть зависимостей.
* `test_runq.c` использует Win32 (`windows.h`, `CreateThread`,
  `WaitForSingleObject`). Перенос теста и замена потоковых примитивов
  выходят за рамки подготовки.

Эти проверки не подтверждают работу планировщика M:N, кражу задач на Linux,
сетевой цикл, повторное использование объектов пула внутри корутины или
совместимость с генерируемым кодом. Заголовки берутся из текущего дерева
Nova. Самостоятельность будущего пакета после переноса предстоит проверить.

## SHA-256 исходных тестов

```text
1bd83c496fc4dc3e6d0ac2e9010753e3012efef53300924972920bc78d900588  test_runq.c
7bea32f0eb52a82c09ada3a72a18d25f167d4b58c048dca1a6f373e9230cd8b6  test_fibers_deep.c
5a9f6c938c2d4ebe7bf90045394bb41094ea077338f5a730fc738012e7681d4f  test_nvchan_pool.c
```

## Воспроизведение из корня дерева на Selectel

Итоговые команды для двух прошедших тестов (Bash). Для проверки ограничения
Win32 отдельно выполнялась команда `cc "${flags[@]}" -fsyntax-only nova_rt/test_runq.c`
без `-D_GNU_SOURCE` под тем же механизмом блокировки. GCC остановился на строке 24
с `fatal error: windows.h: No such file or directory`. Запуска runq не было.

```bash
export S="$HOME/.cache/nova/scratchpad/${BB_THREAD_ID:?}"
mkdir -p "$S"
cd compiler-codegen
NOVA_SLOT_TMP_BASE="$S" nova-heavy-slot bash <<'CHECK'
set -eu
ulimit -c 0
flags=(-I. -D_GNU_SOURCE -O1 -UNDEBUG -DNOVA_USE_LIBUV=1 -DNOVA_GC_BOEHM
       -DGC_THREADS -pthread -fstack-clash-protection -ffunction-sections -fdata-sections)
common=(nova_rt/{fibers,fiber_arena,segv_diag,alloc_boehm}.c)
for t in test_fibers_deep test_nvchan_pool; do
  extra=nova_rt/effects.c
  if [[ $t == test_nvchan_pool ]]; then extra=nova_rt/runtime.c; fi
  cc "${flags[@]}" "nova_rt/$t.c" "${common[@]}" "$extra" \
    -Wl,--gc-sections -lgc -luv -lm -o "$S/$t"
  readelf -d "$S/$t" | grep NEEDED
  timeout 30 "$S/$t" > "$S/$t.log"
  tail -1 "$S/$t.log"
  sha256sum "$S/$t" "$S/$t.log"
done
CHECK
```

## Результат и зависимости

Оба процесса вернули 0. В сборке действует `-UNDEBUG`. Обе программы
используют собственный безусловный `ASSERT` со счётчиками ошибок.
В ELF теста корутин также виден импорт `__assert_fail`. GCC предупреждал
о сочетании inline и noinline. Архивы Nova, Oracle, Carina, Cargo,
общий корпус, X2 и benchmark для этой проверки не использовались.

Общая часть включает реализацию minicoro, арену стеков Linux, установку
диагностики при инициализации GC и аллокатор Boehm. Оба теста включают
`nova_rt/nova_rt.h` и требуют заголовки libuv. Линковщик отбрасывает
неиспользуемые секции. Состав ниже относится к этим флагам и этой базе.

* `test_fibers_deep` — `31/31 passed`. Без `effects.c` не разрешается
  `nova_effect_roots_push` из пути сканирования корней арены.
  Прямые зависимости ELF — libgc.so.1 и libc.so.6.
* `test_nvchan_pool` — `PASS: 45 checks, 0 failed`. Без `runtime.c`
  не разрешаются счётчики пула, таблица регистраций, поколение, блокировки,
  регистрация корня и `nova_runtime_poke_bootstrap_driver`. Для типов
  `dl_phdr_info` и `Dl_info` нужен `_GNU_SOURCE`. Прямые зависимости ELF —
  libgc.so.1, libuv.so.1 и libc.so.6. Импорты libuv включают `uv_async_send`,
  `uv_mutex_init`, `uv_mutex_lock`, `uv_mutex_unlock`, `uv_once`, `uv_sleep`.
  Наличие импорта не доказывает вызов функции.

SHA-256 артефактов конкретного запуска (двоичные файлы зависят от инструментов):

```text
5f7d861fe0af6f0cf984a00022ac7164547a8f1986408a75751f4aa1a4e864ea  test_fibers_deep
16cae6269fc2b28e2574807f462745e64dd1aabcda154898d840c59a0ff93cd3  test_fibers_deep.log
ebff73d4e34db887567d27a8ce26c0a2782364a7f3fc5e252d04f51df1189f3f  test_nvchan_pool
a636a4ff9d3e3ac186b9cd1a6dbc7bd3fe8a8a346e1edd15c80b4b3a1b872984  test_nvchan_pool.log
```

## Граница каналов перед переносом в 0.1.17

В первую очередь стоит отделить общее состояние каналов от механизма
пробуждения. На исходной базе линковка теста каналов без `runtime.c`
оставила восемь неразрешённых символов из этого файла. Их наличие в готовом
ELF можно проверить без повторного запуска теста:

```bash
nm -g --defined-only "$S/test_nvchan_pool" |
  grep -E ' (_nova_select_pool_(takes|misses)|_nova_select_receive(_generation)?|nova_select_receive_(lock|unlock|register_gc_root)|nova_runtime_poke_bootstrap_driver)$'
```

| Символы | Что сохранить при выделении |
| --- | --- |
| `_nova_select_pool_takes`, `_nova_select_pool_misses` | Одна пара атомарных счётчиков для всех единиц трансляции. |
| `_nova_select_receive`, `_nova_select_receive_generation` | Единая таблица регистраций и общий счётчик поколений. Повторное использование id не должно оживлять старую регистрацию. |
| `nova_select_receive_lock`, `nova_select_receive_unlock` | Один мьютекс каталога с инициализацией через `uv_once`. |
| `nova_select_receive_register_gc_root` | Под блокировкой до первой публикации зарегистрировать массив как корень Boehm один раз на срок жизни процесса. |
| `nova_runtime_poke_bootstrap_driver` | Сохранить путь уведомления главного потока при отсутствии `dispatch_ready`. |

Первые семь определений находятся в [runtime.c](../../compiler-codegen/nova_rt/runtime.c#L1965).
Их стоит переносить вместе с состоянием мьютекса. Восьмой символ связан
с планировщиком. [Публикация результата](../../compiler-codegen/nova_rt/channels.h#L2395)
освобождает мьютекс каталога до вызова
[`nova_sched_wake_expected`](../../compiler-codegen/nova_rt/nova_sched.h#L999).
Планировщик сверяет ожидаемую корутину с текущей в слоте. При совпадении
вызывает `nova_goready`, откуда возможен
[вызов драйвера](../../compiler-codegen/nova_rt/nova_sched.h#L215).
В тесте арбитры получают `scope = NULL` и `slot = -1`, поэтому проверка
завершается до пробуждения. Заглушка драйвера могла бы пройти этот тест.

Это граница конкретной линковки с `--gc-sections`. В ELF нет обёрток
[`nvchan_catalogue_*`](../../compiler-codegen/nova_rt/runtime.c#L2009).
При интеграции следует отдельно проверить их сохранность, включая обработку
последней закрытой ветви в `nvchan_catalogue_maybe_all_dead`.

### Критерии приёмки переноса

1. Собрать оба теста из отдельного дерева Вела без доступа к исходникам,
   заголовкам и готовым объектам Nova. Проверить списки зависимостей GCC
   (`-MMD` для каждой единицы трансляции) и карту линковки (`-Wl,-Map=…`).
   Исключить подмену реализаций заглушками.
2. С активными проверками получить 31/31 и 45/45, оба кода выхода 0.
   Сравнить состав проверок с исходными тестами по SHA-256. Совпадение
   хешей ELF после переноса не требуется.
3. При обратном подключении к Nova отдельно проверить реальное пробуждение
   ожидающей корутины и вызовы обёрток из генерируемого кода. Эти сценарии
   остаются за пределами 76 автономных проверок.

## Очередь в ветке Oracle 0.1.17

Ограничение Win32 относится к исходному замеру выше. Для Linux в тест
добавлен адаптер pthreads. После переноса реализации в `vela_runq.h`
на обеих системах проверены T1–T5. Условия и границы проверки приведены
в [плане 224.1](../plans/224.1-vela-module.md).
