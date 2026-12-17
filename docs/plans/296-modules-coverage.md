# План 296 — Карта покрытия модулей

**Статус:** начата сверка [RU](../../spec/modules.ru.md) и
[EN](../../spec/modules.md) по [Oracle 0.1.16](296-spec-consolidation.md#oracle-0116),
коммит `574827559f5b369ebf9dba281e078dd50263f639`.

| Участок | Проверено | Осталось |
| --- | --- | --- |
| D29/D288/D289/D479 | Квалификатор, локальный псевдоним, запрет реэкспорта всего модуля и тождество имён | Неизвестный модуль проверен. Расхождения 38 и 41 |
| D5/D47/D307/D457 | Границы файла, модуля и пакета, ограничение реэкспорта | Парсер блокирует пробу 37. Фасад остаётся открытым. Пропуск проверки параметра в пробе 42 |
| D78/D369/D420 | Формат Git-записи, локальная подмена и статус режима без сети | Проверить несовместимые транзитивные ограничения и границы рабочего пространства |
| D291/D495/D184/D200 | Цикл импорта, инициализация, фильтрация на Linux и экспорт значения | Замыкания, затенение, методы и другие цели |
| D286/D287/D506 | Методы char и расширение str, расхождение 39 | Конфликт и повторная генерация C проверены. Открыты специализации и повторное использование объектов |

## Проверки имён

В каталоге релизных исходников выполнена команда

```sh
nova test spec_tests/conformance/standalone/{p1419_import_alias_file_local,d289_import_last_segment.nv,p1390_same_name_import,p1444_type_import_alias} --full --jobs 3 --toolchain clang
```

Прошли семь результатов. Семь вспомогательных файлов скомпилированы
и пропущены как самостоятельные программы. Проверены псевдонимы
функций и типов, последний сегмент пути, одноимённые импорты и фасад.
Команда `nova check spec_tests/conformance/neg/privfile_free_fn_leak`
отклонила обращение из `b_intruder.nv` к `owner_only` с `E_FILE_PRIV_LEAK`.

## D78 и Git-зависимости

[D78](../../spec/decisions/07-modules.md#current-d78) описывает кэш
Git и `NOVA_OFFLINE=1`. Запись полей проверена по
[lockfile.rs](https://github.com/nv-lang/nova/blob/574827559f5b369ebf9dba281e078dd50263f639/nova-driver-support/src/lockfile.rs#L115-L133),
запрет сети — по [git_cache.rs](https://github.com/nv-lang/nova/blob/574827559f5b369ebf9dba281e078dd50263f639/nova-driver-support/src/git_cache.rs#L61-L69).
В релизе `nova vendor --help` сообщает «unrecognized subcommand 'vendor'».
Проверка команды сама по себе не исключает других способов включения.
В журнале релиза нет действующей нормы об автономном дереве исходников
Git-зависимостей. Пропуск каталога `vendor/` при обходе и
`vendor_src_dirs` для C не вводят такой режим.

Согласованный режим остаётся планируемым. После вступления в силу
сверить прямые и транзитивные зависимости по точным ревизиям, отказ
при несовпадении без обращения к сети и общему кэшу, явное создание
и обновление, неизменность дерева при сборке и сохранение путей
локальных зависимостей.

## Границы пакетов и зависимостей

[Пробы 37–40](296-spec-findings.md#37-видимость-функции-в-пакете)
фиксируют исходники и различия между проверкой, сборкой и исполнением.
Парсер останавливается до проверки видимости D457. Для D479 отсутствующий
член прошёл проверку в обеих записях. Тексты ошибок различаются уже в C.

В прямой зависимости `app → libb` с путями из пробы 40 вызов
`core.local_value()` через `import libb.core` собрался с подменой.
SHA-256 lock-файла до подмены, после сборки и после отказа с отсутствующим
путём совпал. В графе `app → mid → libb` запуск подтвердил применение
корневой подмены, несмотря на предупреждение. Подмену из манифеста
самой зависимости ещё предстоит проверить.

Для записи `libb = { git = "file:///missing", version = "^1.0" }`
вместо прямой зависимости и корневой подмены на `../libb` сборка
с пустым кэшем и `NOVA_OFFLINE=1` остановилась при разрешении версии.
Граф lock-файла использует объявленный источник. Применение подмены
после успешного разрешения Git этой пробой не проверено. Размещение
самой секции `[replace]` в `nova.toml` дало `E_REPLACE_IN_MANIFEST`.

В релизных исходниках прошли 16 тестов следующей выборки.

```sh
cargo test --offline --locked --manifest-path nova-driver-support/Cargo.toml --lib lockfile::tests::
```

В частности, `resolve_reports_a_lock_version_it_could_not_keep`
проверяет разрешение с модельным источником версий, а
`lock_drop_warning_names_both_versions` проверяет текст предупреждения.
Сквозная проверка синхронизации при сборке приведена ниже.

## Инициализация и методы

```sh
nova test spec_tests/conformance/standalone/{spec_module_init_example.nv,f4_no_import_char_methods.nv} spec_tests/conformance/neg/d184_module_ro_init_cycle_neg.nv --jobs 3 --full --toolchain clang
```

Все три результата положительны. Пример D184 вывел `42` при объявлении
зависимости ниже места чтения. Отрицательная фикстура проверяет
`E_MODULE_INIT_CYCLE` для двух привязок. Точный текст цепочки и самочтение
этим не подтверждены. Фикстура D286 проверяет методы `char` без импорта.
Отдельная проба 39 показывает предел проверки D287 для `str`.

## Синхронизация при сборке

В отдельном пакете `locks` с `[lib]` и `src = "."` единственная
зависимость `compress` указана через `git` с URL `file://` локальной
копии nova-compress. Использованы существующие версии, отдельный
`NOVA_HOME` и программа `fn main() Io -> () => println(42)`.
Первичная `nova build main.nv` заполнила кэш при ограничении `^0.1`.
Затем выполнены сборки с `NOVA_OFFLINE=1` на том же кэше.

| Ограничение | Выбор в nova.lock.toml | Наблюдение |
| --- | --- | --- |
| `^0.2` → `^0.1` | 0.1.3, `c4c387fdf145280b7253ede7bf992fe6fbb35359` | `W_LOCK_VERSION_DROPPED`, вывод `42` |
| `^0.1` → `^0.2` | 0.2.3, `88eb50c3d993e3a507a3de3e4ea0ea7a036e3add` | `W_LOCK_VERSION_DROPPED`, вывод `42` |
| Повтор `^0.2` | Та же ревизия, SHA-256 lock-файла совпал | Предупреждения нет, вывод `42` |

Перед снижением ограничения выполнена сборка на `^0.2` для заполнения
кэша. Проверено изменение корневого ограничения. Функции библиотеки
программа не вызывает. В D420 `sync` обозначает внутреннюю синхронизацию
графа. Команда `nova sync` в данном CLI отсутствует.

## Дополнительные проверки модулей

В релизных исходниках выполнены две выборки.

```sh
nova test spec_tests/conformance/{standalone/{d184_module_ro_*,d200_export_ro_private_ok.nv},neg/{d184_module_ro_*nv,d200_export_ro_unqualified_neg.nv},d200_associated_const.nv} --jobs 3 --full --toolchain clang
nova test spec_tests/conformance/standalone/{cfg_target_os_item.nv,cfg_target_os_inactive_item.nv,cfg_target_os_peer_set,target_os_host_target_separation.nv} --jobs 3 --full --toolchain clang
```

Первая дала девять успешных результатов и один вспомогательный файл
без точки входа. Проверены самочтение, смешанный граф обычных и
квалифицированных привязок, цикл в нём, связанная константа, закрытая
привязка и отказ при экспорте неквалифицированной. Во второй прошли
четыре результата. Это запуск на Linux, без исполнения на других ОС.

Дополнительные пробы в пакете из [находки 41](296-spec-findings.md#41-вызов-с-квалификатором-по-умолчанию-в-println)
проверялись через `nova check` и для положительных программ через
`NOVA_MULTI_TU=1 nova build` с запуском результата.

- D479. В одном файле `bad.nv` с модулем `probes.bad` сравнили
  `import probes.absent.{Missing}` с `println(Missing.MAX)` и
  `import probes.absent` с `println(absent.Missing.MAX)`. Полный вывод
  проверки совпал побайтно. Назван `absent`, дальнейшие сегменты опущены.
- D495. При `import probes.other.{read_cycle}` локальная функция
  `fn read_cycle() -> int => "inactive"` под `#cfg(target_os = "windows")`
  не затенила импорт. Вызов `println(read_cycle())` вывел `42`.
- D200. В `probes.pubval` объявлены `export type Settings { ro n int }`,
  `fn seed() -> int => 41` и `export ro Settings.TOP int = seed()`.
  После `import probes.pubval.{Settings}` вызов `println(Settings.TOP)`
  вывел `41`. Проба ограничена этим способом импорта.
- D287. В `probes.exa` и `probes.exb` объявлены
  `export fn str @check_xyz() -> int => 1` и такой же метод с результатом
  `2`. Проверка с обоими импортами и `println("abc".check_xyz())`
  дала `E_METHOD_REDEFINITION`. С первым импортом программа вывела `1`.

### Цикл импорта и генерация C

В `probes.left` с импортом `probes.right` объявлены
`export fn seed() -> int => 41` и
`export fn read_cycle() -> int => right.next_cycle()`.
В `probes.right` с импортом `probes.left` объявлена
`export fn next_cycle() -> int => left.seed() + 1`.
Входной модуль импортирует `probes.left as alpha` и печатает
`alpha.read_cycle()`. Импорты образуют цикл, вызовы завершаются.

Две сборки `NOVA_MULTI_TU=1 nova build main.nv --keep-artifacts`
с отдельными каталогами временных файлов дали вывод `42`. Списки
`sha256sum *.c *.h` совпали для 31 файла C и `main_common.h`.
Для трёх модулей пакета получены отдельные единицы трансляции.
Вариант с квалификатором по умолчанию разобран в находке 41.

## Сверка перед приёмкой на Oracle 0.1.18

- [D371](../../spec/decisions/07-modules.md#L2383) и [D13](../../spec/decisions/08-runtime.md#current-d13).
  [RU](../../spec/modules.ru.md#импорт-прелюдии) · [EN](../../spec/modules.md#prelude-imports).
  Пройдены `d13_no_prelude_panic_assert_intrinsic`,
  `d371_partial_prelude_collections` и отрицательная `prelude_suppressed_neg`.
  Наследование настройки, конфликт атрибутов и подавление предупреждения
  сверены по решению, отдельной пробы в этой серии не было.
- [D267](../../spec/decisions/10-overloading.md#L483).
  [RU](../../spec/modules.ru.md#методы-из-других-модулей) · [EN](../../spec/modules.md#methods-across-modules).
  Пройдены `d267_method_coherence_extension` и `neg_override_str_to_lower`.
  Затенение всего типа отдельно не проверялось.
- [D471](../../spec/decisions/07-modules.md#L2934).
  [RU](../../spec/modules.ru.md#зависимости-пакетов) · [EN](../../spec/modules.md#package-dependencies).
  Выбор драйвера и отказ при его отсутствии сверены по решению.
  Компоновку с C++ и поведение MSVC в этой серии не проверяли.
