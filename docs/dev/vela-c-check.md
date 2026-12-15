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
