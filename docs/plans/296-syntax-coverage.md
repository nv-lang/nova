# План 296 — Карта покрытия синтаксиса

**Статус:** сверка [RU](../../spec/syntax.ru.md) и [EN](../../spec/syntax.md)
начата по Oracle 0.1.16, коммит `574827559f5b369ebf9dba281e078dd50263f639`.
Проверка примеров охватывает главу целиком. Первичная сверка норм проведена по всем 35 разделам.
Границы проверки на Oracle 0.1.17 описаны в конце карты.

| Участок | Проверено | Осталось |
| --- | --- | --- |
| D48, D467 | Формы с тегом и без него, блочный отступ, экранирование, продолжение строки и отказ при сыром переносе | Отдельный вход CRLF, крайние значения Unicode, точный текст подсказок |
| D412 | Байты, `embed`, `embed_dir`, `embed_str`, маски, пересборка, [ссылки, размер и изоляция записи](#встраивание-и-числовые-методы) | Равенство порогу, число файлов, удаление, рост копии, `consume` |
| D44, D186, D229, D258, D374, D419, D422 | Интерполяция, формы вывода, параметры и диагностика | Находка 43, собственный вызов `pad`, границы преобразований |
| D49, D452 | Разделители, переносы, логические операторы | Находки 44 и 45, перенос перед `?` |
| D44, D489, D491 | Суффиксы, диапазоны, точность, позиции и ветви | Сопоставить остальное с картой преобразований |
| D176, D184, D216, D246, D445, D486 | Имена и содержимое, аннотации параметров и результатов, деструктуризация | Находки 46–48 |
| D347 | Повторная привязка, захваты, параметр, обязательства потребления | R5 отложен, затенение ресурса во вложенном блоке |
| D22, D62, D448 | Контекст, первый вызов, захваты, строка полной формы | №2149, находки 49–50, обработчик вокруг создания |
| D23, D40, D43, D45 | Формы тела, тип результата, ранний выход | Находки 54–55, выход из `with` при вложении |
| D132, D181, D326, D409, D480 | Автовозврат получателя, результат-ссылка, позиции и время жизни | Находки 51–53, №1184, проекции и вложенные вызовы |
| Разделы 13–22 | От операторов до режимов параметров, см. тематические проверки ниже | Сверить пробелы по итогам аудита |
| D43, D69, D102, D199, D482, D484 | Связывание и вычисление аргументов | Находка 64, №1096, отдельные формы вызова |
| D28, D62, D448 | Сигнатуры, строгая проверка и границы вывода | №2137, предупреждения и подавление |
| D24, D256, D421, D61, D87, D434, D459 | Контракты и обработчики | Находки 65 и 66, границы проверок ниже |
| D50, D71, D75, D92, D94, D408, D414, D415, D442, D449, D503 | Запуск, сроки, передача, выбор и ожидания | Находка 69, границы проверок ниже |
| D63, D448, D493 | Запрет в блоке, файле и строке слота | Не обобщать проверку Exclusive на будущие маркеры |
| D32, D131, D172, D175, D326, D447, D473, D488 | Размещение, копирование и передача | Порог для результата и фактическое размещение захватов |
| Протоколы | Сверены сигнатуры, поиск методов и подстановка функций | Находки 20, 21, 70–73 |
| Параметры типов и ограничения | Сверены ограничения и множества | Находки 74 и 75 |
| Преобразования типов | Сверены с `conversions` | Находка 76 и №1983 |
| Разделы 33–35 | Тесты, отчёты об отказах и литералы | Находки 77 и 78, граница cap при раскрытии |

## Примеры главы

В корне рабочей ветки выполнена команда с релизным бинарным файлом.

```sh
nova test $(awk '/nova-example:/ {print substr($3,4)}' spec/syntax.md) --jobs 3 --full --toolchain clang
```

Прошёл 21 результат. У 20 носителей содержимое совпало с релизным
деревом при сравнении через `cmp`. Файл
`spec_tests/conformance/standalone/spec_pointer_bulk_example.nv`
взят из рабочей ветки, в релизном дереве его нет. Эти результаты
относятся к рабочим исходникам, проверенным релизным компилятором.

## Строки и байты

В дереве релизных исходников выполнена отдельная выборка.

```sh
nova test spec_tests/conformance/{d48_tagged_template.nv,d412_hex_blob_embed.nv,neg/{d412_*.nv,p277_str_raw_newline_neg.nv},standalone/d467*.nv} --jobs 3 --full --toolchain clang
```

Прошли 11 результатов. Две программы с блоками тестов покрывают
шаблоны и байты. Четыре самостоятельные программы проверяют вывод
для продолжения строки, экранирования, блочного отступа и интерполяции
без тега. Пять отрицательных носителей проверяют отказ для сырого
переноса, нечётного числа цифр, постороннего символа, отсутствующего
файла и пути, заданного выражением.

## Встраивание и форматирование

В каталоге релизных исходников выполнена команда

```sh
nova test spec_tests/conformance/{d412[de]*.nv,standalone/d412[de]*.nv,neg/d412[de]*.nv,d422*.nv,neg/d422*.nv,d229_debug_format_spec.nv} --jobs 3 --full --toolchain clang
```

Прошли 28 результатов. Из них 11 с блоками тестов, 13 отрицательных
и четыре с ожидаемыми предупреждениями. В последней группе раннер
завершает проверку до исполнения программы. Предупреждения об NFC,
не-ASCII и пустом результате не доказывают выполнение утверждений
о поиске и размере каталога.

### Отдельные пробы D412

В пакете `literals` версии `1.0.0` с `[lib]` и `src = "."`
выполнены `nova check main.nv`, затем повторные `nova build main.nv`
и `./main` при неизменном исходном тексте.

```nova
module literals.main
fn main() Io -> () {
    ro files = embed_dir("assets", glob: "**.txt")
    println(embed_str("assets/a.txt"))
    println(files.len())
    println(files.get("a.txt").unwrap().len())
}
```

| Состояние перед сборкой | Строки вывода |
| --- | --- |
| Только `a.txt` с текстом `one` без переноса | `one`, `1`, `3` |
| В `a.txt` записано `second`, добавлен `b.txt` | `second`, `2`, `6` |
| Добавлен только `c.txt` | `second`, `3`, `6` |
| В `a.txt` записано `apple` | `apple`, `3`, `5` |

При повторной серии в каталоге были также файлы `x`, `nested/x`
и `.x`, которые не соответствуют маске. Подтверждено обновление
результата сборки. Вклад каждого из двух вызовов в отслеживание
изменения содержимого `a.txt` не разделён.

В отдельной программе с теми же тремя дополнительными файлами
`embed_dir("assets", glob: "**/x")` дал длину `1`, `has("x")` вернул
`false`, а `has("nested/x")` — `true`. Для
`embed_dir("assets", glob: "?x", hidden: true)` проверка `has(".x")`
вернула `true`. При вызове `embed_str("invalid.bin")` для байтов
`61 62 63 FF` команда `nova check` дала `E_EMBED_NOT_UTF8` с текстом
`first invalid byte at offset 3`.

Для проверки поиска при исполнении в каталоге `accents` создан один
файл с именем `cafe` + U+0301 + `.txt`. Проверка `embed_dir("accents")`
дала `W_EMBED_DIR_NON_ASCII_PATH`. После сборки и запуска метод `has`
вернул `true` для `"café.txt"` с U+00E9 и `false` для каждого из ключей
`"cafe\u{301}.txt"`, `"./café.txt"` и `"Café.txt"`. При замене
`has(key)` на `get(key).is_some()` отдельный запуск дал ту же последовательность.

### Отдельные пробы D229, D258 и D422

Проверка, сборка и запуск программы дали `0x0000FF|**255**|ét|3.1`.

```nova
module literals.fmt
fn main() Io -> () {
    ro n = 255
    ro word = "été"
    ro v = 3.125
    println("${n:#08X}|${n:*^7}|${word:.2}|${v:.1}")
}
```

В отрицательных пробах оставлены `ro n = 255` и одна вставка
в `println`. Для каждого варианта выполнен `nova check`.

| Вставка | Диагностика |
| --- | --- |
| `${n:}` | `E_FORMAT_SPEC_EMPTY` |
| `${n:.}`, `${n:-}` | `E_BAD_FORMAT_SPEC` |
| `${n:xz}` | `E_FORMAT_SPEC_TRAILING` |
| `${n:q}`, `${n:e}`, `${n:E}` | `E_FORMAT_SPEC_UNKNOWN` |

В контрольной программе из [находки 43](296-spec-findings.md#43-однострочный-вывод-вместо-многострочного-debug)
с тремя вставками оставляли по одному протоколу. С одним `Display`
получена `E_DEBUG_PRINTABLE_NOT_IMPLEMENTED` на `${p:?}`, с одним
`Debug` — `E_INTERP_NO_DISPLAY` на `${p}`. Когда остались только
`#impl(Display)` и `${p:#?}`, проверка прошла, а генерация кода
при сборке дала `E_BAD_FORMAT_SPEC`. Ограничение повторного заполнения
для составных типов перенесено из раздела реализации D422.
Самостоятельный вызов `f.pad` в этой серии не проверялся.

## Разделители, литералы и привязки

В дереве релиза выполнены три выборки. В первой прошли 19 результатов,
во второй 14, в третьей 4. Всего из 37 результатов 23 отрицательных.

```sh
nova test spec_tests/conformance/{d49_statement_separator_newlines,d452_match_arm_separator,d44_numeric_literals,d227_numeric_literal_inference,d176_ro_type_modifier,d347_same_scope_rebinding,rebind_pos,standalone/{spec_separator_example,spec_numeric_literal_example,spec_rebinding_example,rebind_nested_self_init_reads_old_binding,r2057_wide_int_literal_unsigned},neg/{rebind_*,d227_numeric_literal_range_neg,r2057_wide_int_literal_signed_neg,p1646_literal_arm_out_of_range_neg,p1692_literal_tails_out_of_range_neg}}.nv --jobs 3 --full --toolchain clang
nova test spec_tests/conformance/{neg/p264*.nv,neg/p1593*.nv,standalone/p1593*.nv} $(find spec_tests/conformance -name d246_mutability_axes_split.nv -o -name param_type_pos_mut_r2_split_retracted_neg.nv -o -name d246_redundant_param_ro_prefix_neg.nv) --jobs 3 --full --toolchain clang
nova test spec_tests/conformance/neg/{d246_redundant_return_mut_neg,d246_redundant_param_ro_type_neg,return_consume_prefix_retracted_neg,return_consume_postfix_retracted_neg}.nv --jobs 3 --full --toolchain clang
```

Первая выборка включает три носителя примеров главы, уже учтённые
в первоначальной проверке. Эти результаты нельзя складывать с числом
уникальных примеров. Фикстуры `p264_*` проверяют запрет склейки,
точки с запятой между ветвями и запятой при переносе. Пробы
[44–45](296-spec-findings.md#44-словесные-логические-операторы)
отделяют словесные формы и унарный плюс от положительных переносов.

### Числовые литералы

`p1593_*` проверяют представимость в объявлении, аргументе и образце,
сравнение с `u8` и переполнение `f32` обоих знаков. Пробы `r2057_*`
касаются границы знакового целого, а `p1646_*` и `p1692_*` —
границ в ветвях. См. также [карту преобразований](296-conversions-coverage.md).

В отдельных файлах с модулем `bindings.bad` и единственным объявлением
на отдельной строке в `fn main() { … }` команда `nova check bad.nv`
дала следующие результаты.

| Объявление | Диагностика |
| --- | --- |
| `ro x = 100u32`, `ro x = 1.5f32` | `E_STMT_SEP_MISSING` на суффиксе |
| `ro x int = 2.0` | `E7301` |
| `ro x u8 = -1`, `ro x f32 = 1e40` | `E_LIT_OUT_OF_RANGE` |
| `ro x f32 = 16777217` | `E_LIT_INEXACT` |
| `ro x: int = 1` | Ожидался тип, получено двоеточие |

Код отказа на суффиксе отражает разбор конкретной программы.
D44 запрещает суффикс, но не требует именно этого кода.

### Аннотации и режимы

В модуле `bindings.axes` с объявлением `type Point value { mut x int }`
внутри `fn main() Io -> ()` создавали привязку с начальным значением
`Point { x: 1 }`, выполняли одну операцию и печатали `p.x`. Для каждой
операции проверен отдельный вариант. Успешные варианты собраны и запущены.

| Привязка | `p.x = 2` | `p = Point { x: 2 }` |
| --- | --- | --- |
| `ro p mut Point` | Вывод `2` | `E_LOCAL_NOT_MUT` |
| `mut p ro Point` | `E_READONLY_FIELD` | Вывод `2` |

В отдельной программе `ro (mut a, b) = (1, 2)`, затем `a = a + b`
и `println(a)` дали `3`. На уровне модуля `mut x = 1` и `consume x = 1`
отклонены с `E_MUT_AT_MODULE_LEVEL` и `E_CONSUME_AT_MODULE_LEVEL`.
Пределы переноса в другую привязку, модификаторов результата
и диагностики инициализатора приведены в [находках 46–48](296-spec-findings.md#46-модификатор-mut-в-типе-результата).

### Повторная привязка

`d347_same_scope_rebinding` проверяет затенение параметра, смену типа,
захват прежней привязки замыканием и `defer`, восстановление внешнего
имени. Отрицательные носители проверяют потерю живого обязательства
в той же области и использование старого типа. Они не проверяют
потерю обязательства во вложенной области.

В `bindings.shadow` внутри `fn main() Io -> ()` за `ro x = 1`
на отдельных строках следовали `ro x = 2` и `println(x)`. Во втором
варианте повторное объявление заменили на `ro x = x + 1`.
Обе проверки `nova check shadow.nv` и оба запуска `nova lint shadow.nv`
прошли без замечаний. Реализация R5 отложена в
[плане 181](181-same-scope-rebinding.md) и зарегистрирована как
`M-181-w-shadow-unrelated-lint`. Подавление предупреждения не проверено.

## Замыкания, тела функций и возвращаемые значения

В релизных исходниках Oracle 0.1.16 выполнены две выборки.

```sh
nova test spec_tests/conformance/{d22_*.nv,d40_*.nv,d45_*.nv,standalone/{spec_closure_example,spec_function_body_example,spec_reference_return_example,p1572_block_tail_type_ok,p1875_match_block_tails,d45_block_body_legit_unit_forms}.nv,neg/{d45_*,p1875_match_block_tail_*,d326_ref_escape_addr_self_neg}.nv} --jobs 3 --full --toolchain clang
nova test spec_tests/conformance/{d23_return_early,d409_self_return_auto,d326_reflocal,d326_ref_heap_norm,neg/{d409_explicit_self_return_neg,d409_return_wrong_value_neg,d188_v3_closure_capture_neg,p1611_closure_return_float_into_int_neg,d326_ref_type_position_field_neg,d326_ref_type_position_typearg_neg,d326_param_form_bare_ref_neg,d326_param_form_mut_ref_neg,d326_param_form_ro_ref_neg}}.nv --jobs 3 --full --toolchain clang
```

Первая дала 19 успешных результатов, включая восемь отрицательных.
Вторая дала 13, включая девять отрицательных. Повторно проверены три
носителя главы из первой выборки примеров. В частности,
`spec_reference_return_example.nv` вывел `7`. Карина в этой серии
не проверялась. Успех `d326_reflocal` подтверждает расхождение
с D480, описанное в [находке 51](296-spec-findings.md#51-именованные-локальные-ссылки).

### Захваты и сигнатуры

В пакете из [находки 49](296-spec-findings.md#49-вывод-сигнатуры-краткого-замыкания)
проверка и сборка двух следующих программ прошли. При запуске первая
вывела `1`, `2`, `2` на отдельных строках. Вторая вывела `1`, `2`, `1`.

```nova
module functions.shared
fn main() Io -> () {
    mut n = 0
    ro inc fn() -> int = || { n = n + 1; n }
    ro read fn() -> int = || n
    println(inc())
    println(inc())
    println(read())
}
```

```nova
module functions.factory
fn make() -> fn() -> int {
    mut n = 0
    || { n = n + 1; n }
}
fn main() Io -> () {
    ro f = make()
    ro g = make()
    println(f())
    println(f())
    println(g())
}
```

Первая проба проверяет общую привязку внутри одной функции, вторая —
независимость разных вызовов фабрики. Сохранение общего состояния двух
замыканий после возврата пары не подтверждено. Вариант
`fn make() -> (fn() -> int, fn() -> int)` с `mut n = 0` и хвостом
`(|| { n = n + 1; n }, || n)` прошёл проверку, но после двух
деструктуризаций результата линковка не нашла `nova_fn_inc`,
`nova_fn_read`, `nova_fn_other` и `nova_fn_peek`. Минимальный носитель
без захвата приведён в [находке 50](296-spec-findings.md#50-вызов-замыканий-из-возвращённого-кортежа).

Краткие формы `ro f = |x int| x` и `ro f = |x| => x` проверка отклонила.
Внутри `fn main() Io -> ()` объявление
`ro f fn(int) -> int = |x| { if x < 0 { return 7 }; x }` проверено
с переносом строки перед последним `x` вместо точки с запятой.
Вызовы `println(f(-1))` и `println(f(3))` вывели `7` и `3`.
Ранний выход не прервал вызывающую функцию.

### Эффекты полной формы

Проверка `nova check fx.nv --strict-effects` воспроизвела №2149
на объявленной транзитивной зависимости от `Time`. В каждом варианте
использованы `module functions.fx` и `fn tick() Time -> int => 1`.

| Остальное объявление | Результат |
| --- | --- |
| `fn make() Time -> fn() -> int => fn() -> int => tick()` | Пропущен обязательный отказ по D22 |
| `fn make() Time -> fn() -> int => fn() Time -> int => tick()` | Принято, эффект объявлен у замыкания |
| `fn make() -> fn() -> int => fn() -> int => tick()` | `E_UNDECLARED_TRANSITIVE_EFFECT` |
| `fn make() -> int => tick()` | `E_UNDECLARED_TRANSITIVE_EFFECT` |

Здесь проверялись только сигнатуры и тела. Сборка и выполнение для
этих четырёх вариантов не проводились. Пустая строка типа результата
`fn() -> int` допускает дополнительные эффекты по D448. Она не снимает
проверку тела самого замыкания.

### Тела функций и результаты

`d45_missing_return_type_*` проверяют обязательный тип результата блока
с литералом, вызовом, `if`, `match` и явными возвратами во всех ветвях.
`d409_self_return_auto` и два отказа D409 отделяют автоматический
возврат получателя от явного возврата. Пробы [54–55](296-spec-findings.md#54-возврат-из-ветви-match)
разделяют ветвь `match` и блок после вызова. Возврат ссылки на локальную
переменную и избыточный `ro` проверены отдельно от допустимого возврата
места параметра `mut`. См. [находки 52–53](296-spec-findings.md#52-возврат-ссылки-на-локальную-переменную).

## Повтор №2149 на Oracle 0.1.17

На `4010542fe` для `fn tick() Time -> int => 1` команда
`nova check fx.nv --strict-effects` в модуле `functions.fx` дала
следующие результаты. Каждая строка проверена в отдельной редакции файла.

| Объявление | Результат |
|---|---|
| `fn make() Time -> fn() -> int => fn() -> int => tick()` | E_UNDECLARED_TRANSITIVE_EFFECT |
| `fn make() Time -> fn() -> int => fn() Time -> int => tick()` | Принято |
| `fn make() -> int => tick()` | E_UNDECLARED_TRANSITIVE_EFFECT |
| `fn make() -> fn() -> int => fn() -> int => tick()` | E_UNDECLARED_TRANSITIVE_EFFECT |

Пропуск устранён на этом носителе. Проверка не измеряет минимальность
строки эффекта типа функции и не охватывает краткие замыкания.

## Операторы, числовые методы, имена и типы

На Oracle 0.1.17 `4010542fe` из корня релизных исходников выполнены
две выборки `nova test <пути> --jobs 3 --full --toolchain clang`.
Пути отсчитываются от `spec_tests/conformance/`. Первая выборка дала
21 успешный результат, вторая — 11.

| Участок | Источники и предел доказательства |
|---|---|
| Операторы | D46, D183, D238, D240, D363, D470. В первой выборке все файлы с префиксами `d46_`, `d240_`, `d363_`, `d470_slice_forms`, `spec_operator_example` в корне, `neg/` и `standalone/`. Во второй — `m234_bitnot_pos`, `neg/m234_bitnot_*`, `neg/str_concat_plus_neg`. |
| Числовые методы | Сигнатуры `f32` и `f64` в `std/src/runtime/math.nv`, результат разбора в `std/src/runtime/float_parse/door.nv`. Вторая выборка включает `standalone/spec_numeric_literal_example` с вызовом `f64.hypot`. Отдельные пробы `atan2`, `clamp` и разбора строк см. в [волне 36](#встраивание-и-числовые-методы). |
| Имена | D30. В первой выборке `d237_protocol_method_naming`, во второй `t1_pos_two_char_name_ok` и `neg/t[4-7]_neg_single_char_*`. Диагностика длины имени не доказывает проверку стилевых рекомендаций. |
| Объявления | D17, D52, D215, D310, D406. В первой выборке `d52_type_forms`, `d215_*`, `d310_*`, `d406_enum*` и `neg/d406_enum*`. Успех носителя D52 выявил расхождение с D406. Отдельная пара проверок записана в находке 56. |

## Временные ресурсы и создание значений

Oracle 0.1.17 `4010542fe`, Linux x86_64. Из корня исходников тега
в Bash получено 15 успешных результатов.

```bash
nova test spec_tests/conformance/{d37_*,d38_*,d372_*,d372_canonical/*,standalone/{d38_*,d477_*,spec_value_construction_example},neg/d477_*}.nv --jobs 3 --full --toolchain clang
```

| Участок | Что проверено |
|---|---|
| D476, D188, D133, D432 | Вне штатной выборки сопоставлены две формы блока и временный получатель. Программа и вывод в находке 18. Открыты изменяемый заём, порядок нескольких ресурсов, короткое замыкание и повторное вычисление условия цикла. |
| D477, D488 | Пять отрицательных носителей D477 и два положительных. Построение дерева и чтение значений не доказывают размещение в памяти. |
| D37, D38, D372 | Доступ к полям, создание массива, статические вызовы и исполняемый пример главы. Позиционный конструктор и именованный контроль дополнительно проверены в находке 23. |
| D55 | Для `type Pixel { x int, y int }` в теле `fn main() -> ()` проверка приняла обе привязки главы. Повтор `ro p Pixel = Pixel { x: 2, y: 3 }` дал `redundant type prefix on record literal`. Проверка без сборки. |
| D54, D478 | Три варианта привязки с двумя видимыми суммами проверены и собраны отдельно. Пропущен отказ для неоднозначного имени без аннотации, находка 57. |

## Сопоставление и деструктуризация

На Linux x86_64 с опубликованным Oracle 0.1.17 из исходников
`4010542fe1c2bfb200e45002a720f641009c6d34` прошли 25 проверок.
Команда для Bash из корня исходников релиза приведена ниже.

```bash
shopt -s nullglob
nova test spec_tests/conformance/{standalone/{d19_*,d486_*,d487_*,match_consume_scrutinee,p1386_match_consume_arm_exit,spec_matching_example,spec_record_pattern_example,spec_control_flow_example},d461_*,neg/{d157_*pattern*,d157_nested_tuple_consume_required_neg,d461_*,d486_*,d487_*pattern*,*match*exhaust*}}.nv --jobs 3 --full --toolchain clang
```

| Источник | Наблюдение и граница проверки |
|---|---|
| D19, D40, D23 | Три примера главы прошли. Программа находки 54 вывела `7` и `12`. Решение о `return` в ветви остаётся за владельцем. |
| D65, D489 | Отрицательная фикстура D65 проверяет неполное покрытие суммы. Все множества типов, числовые границы и диагностику каждого непокрытого варианта здесь не проверяли. |
| D157, D461, D487 | Проверены потребление источника, выход из ветви, отбрасывание линейного значения, обязательные маркеры и зарезервированные имена в образцах. Полная матрица неявной передачи остаётся открытой. |
| D34, D486 | Проверены режимы в условиях и три примера главы. Отдельные пробы в находках 15, 58 и 59. Находка 17 касается Карины, её не запускали. |
| D485 | Контроли и границы диагностики см. в [волне 38](#выходы-из-цикла). Типизация выходов со значением не проверена. |

Отдельные пробы использовали пакет и команды находки 58. Для находки 15
в контроле `bound` заменяли заголовок на `for (a int, b) in pairs` или
`for (a str, b) in pairs`. Для находки 16 в теле `main` объявляли
`ro a = loop { break 42 }` и на следующей строке вызывали `println(a)`.

По №1510 следующий модуль прошёл проверку и сборку, но вывел `12`
дважды. По D19 и D486 ожидаются `12` и `21`. Пример главы с двумя
отдельными ветвями не проверяет перестановку имён в альтернативах.

```nova
module functions.orpat
type Choice enum Pair(int, int) | Swap(int, int)
fn score(c Choice) -> int => match c {
    Pair(a, b) | Swap(b, a) => a * 10 + b
}
fn main() Io -> () {
    println(score(Choice.Pair(1, 2)))
    println(score(Choice.Swap(1, 2)))
}
```

## Методы, статические функции и делегирование

Сверены D35 с поправкой D458, D39, D30, D133, D175, D246, D484,
D220 с уточнением D281, D307, D457, D286 и D287. В истории отказов
для D39 снят автоматический выбор имени в `use Type`. Явный маркер
`use _ Type` описан отдельно в D39. План 273 переносит реализацию
аннотаций и вызова D458 до v0.2. Пример D35 с позиционным получателем
не заменяет поправку D458.

На опубликованном Oracle 0.1.17 Linux x86_64 из исходников
`4010542fe1c2bfb200e45002a720f641009c6d34` выполнены две выборки
в Bash. Прошли 12 и 3 проверки соответственно.

```bash
nova test spec_tests/conformance/{d35_*,d39_*,standalone/{spec_delegation_example,p1627_eval_order_hoisted_forms},neg/{p1635_*,p1636_*,method_value_static_form_neg},mvinfer_*method_value}.nv --jobs 3 --full --toolchain clang
nova test spec_tests/conformance/{d220_priv_field_visibility,d281_module_priv_field,neg/neg_vec_priv_field_bare_access}.nv --jobs 3 --full --toolchain clang
```

Отдельные пробы использовали команды находки 60. Для таблицы
ниже менялись последние две строки тела `main`.

```nova
type Account { priv total int }
fn Account.new(total int) -> Account => { total }
fn Account @plus(n int) -> int => @total + n
fn Account mut @add(n int) -> () { @total += n }
fn main() Io -> () {
    ro a = Account.new(3)
    ro f = Account.@plus
    println(f(a, 2))
}
```

| Вариант | Результат |
|---|---|
| Исходный код и `ro f = \|\| a.plus(2)` с `println(f())` | Обе программы вывели `5`. |
| `a.(f)(2)` вместо `f(a, 2)` | Отказ разбора после точки. |
| `ro f = a.@plus` и `println(f())` | E_BOUND_METHOD_REMOVED. |
| `ro f = Account.new` и `println(f(3).total)` | Проверка прошла, при сборке E_METHOD_VALUE_STATIC_UNSUPPORTED. Для замыкания см. находку 62. |
| `a.add(2)` | E_LOCAL_NOT_MUT. С `mut b = Account.new(1)`, `b.add(2)` и `println(b.plus(0))` получено `3`. |
| `println(a.total)` | Для `priv` получено `3`, для `priv(type)` отказ E_PRIV_FIELD_READ. |
| `priv(type)` и `println(a.plus(2))` | Фабрика и метод имеют доступ, вывод `5`. Переименование метода в `@total` с вызовом `a.total(2)` дало `5` при одноимённом поле. |
| `priv(type)` и `fn Account @other(b Account) -> int => b.total` | Вызов `a.other(a)` дал `3`. Прочитано поле через параметр того же типа. Разные объекты не проверялись. |

Для `type Wrap { use a Account }` и `priv(type) total` после
`ro w = Wrap { a }` явное чтение `w.a.total` отклонено с E_PRIV_FIELD_READ.
Короткое `w.total` прошло проверку и остановилось при сборке C на
отсутствии поля, как в находке 19. Успешный доступ к закрытому полю
через делегирование не подтверждён.

```nova
type Ticket consume { n int }
fn Ticket consume @take() -> int => @n
fn main() Io -> () {
    consume t = Ticket { n: 7 }
    println(t.take())
}
```

Получено `7`. Повтор той же строки вывода отклонён как использование
потреблённой переменной. Проверки p1635 и p1636 покрывают запись поля
и изменяющий вызов по цепочке. Границу `*mut T` отдельно не проверяли.

Для `type Wrap { use _ Account }` с пустым телом `main` проверка и
сборка прошли. Два таких поля одного типа прошли проверку, сборка
отклонила повтор как `multiple anonymous embeds`. Проба не вызывает
методы анонимного поля. Отдельно проверены находки 19, 60 и 61.
Тест p1627 не доказывает порядок вычисления при всех преобразованиях.
Межмодульную видимость и конфликт расширений повторно не прогоняли.

## Параметры, указатели, ссылки и изменяемость полей

На опубликованном Oracle 0.1.17 Linux x86_64 из исходников
`4010542fe1c2bfb200e45002a720f641009c6d34` прошли 36 и 6 проверок.
В копию исходников в каталоге временных файлов добавлен только для
этой выборки пример `spec_tests/conformance/standalone/spec_pointer_bulk_example.nv`
из рабочей ветки `128f4f8df`. В теге этого файла нет. Команды для Bash
выполнены из корня копии после добавления примера.

```bash
nova test spec_tests/conformance/{d175_*,d326_ref*,d216_ptr*,standalone/{d246_readonly_view_return_ok,spec_reference_return_example,spec_pointer_bulk_example},neg/{d175_*,d326_ref*,d326_param_form*,d216_ptr*,d246_*}}.nv --jobs 3 --full --toolchain clang
nova test spec_tests/conformance/{standalone/mut_param_value_vs_heap_semantics,d326_mode_overload_axis,neg/{d326_mut_arg_not_mutable_neg,mut_heap_param_rebind_warn,p1452_str_bytes_mut_param_neg,parser_err_consume_mut_param}}.nv --jobs 2 --full --toolchain clang
```

| Источник | Наблюдение и граница проверки |
|---|---|
| D84, D326 | Проверены различия между изменением объекта и заменой значения, предупреждение о перепривязке, недопустимый аргумент и пересечение путей. `d326_mode_overload_axis` проверяет кучевой тип. Покрытие перегрузок `mut` для примитивов и `value` не заявлено. |
| D216, D483 | Пример копирования, фикстуры расстояния, копирования, байтовых методов и владения прошли. `d216_ptr_dist_renamed_neg` проверяет E_POINTER_DIST_RENAMED для `dist`. Прямой доступ к цели проверен отдельно в находке 10. |
| D480 | В выборке проверены запрещённые позиции, нормализация и пример возврата. Успех `d326_reflocal` означает расхождение с нормой. Для находок 52 и 53 использованы программы из реестра, пакет `functions` из находки 49 и команды из находки 63. Обе программы из находки 52 только проверены и собраны. |
| D175, D246 | Прошли обе фикстуры D175 и проверки ограничений режима. Дополнительная матрица из шести программ обнаружила две недопустимые записи через поле с типом `ro Inner` (находка 63, №1495). |

При `type Pair value { a int, b int }`, `mut p = Pair { a: 1, b: 2 }`
и `fn sum(x int, mut y int) -> int => x + y` проверка приняла
`sum(p.a, p.b)` и отклонила `sum(p.a, p.a)` с E_REF_ALIAS_OVERLAP.
Для `mut a = [1, 2]` вторая позиция `a[1]`, `a[0]` или `a[j]` дала
E_MUT_ARG_NOT_MUTABLE. По этой пробе нельзя судить о сравнении
индексов при проверке пересечения путей.

## Аргументы и эффекты в сигнатуре

Oracle 0.1.17 Linux x86_64, исходники `4010542fe1c2bfb200e45002a720f641009c6d34`.
SHA-256 исполняемого файла `nova` —
`6de86ab3940050cfc4850305ebe130c2021987bfccaf9581877663ea7018c0c0`.
В каталоге релиза выполнены два набора `nova test` с
`--jobs 3 --full --toolchain clang`. Прошли 14 и 4 результата.
Пути ниже относительно `spec_tests/conformance/`, расширение `.nv`.

- Первый набор — `d102_static_generic_static_defaults`,
  `d102_named_args_default_params`, `d62_raw_effect_op_pos`,
  `neg/d62_raw_effect_op_undeclared_neg`, `neg/m145_named_tuple_named_arg_no_default_neg`,
  `m_ice_named_tuple_positional_defaults_pos`, `m145_named_tuple_destructure_and_d102_pos`.
  Из `standalone/` взяты `effects_handler_example`, `freefn_named_default_arg_shift`,
  `m799_default_arg_call_in_spawn`, `p1147_default_arg_breaks_elvis_laziness`,
  `p338_default_arg_fn_type_return`, `spec_default_argument_example`,
  `spec_function_body_example`.
- Второй набор — `d69_variadic_params` (включая пустой пакет),
  `d43_trailing_block_and_fn`, `d85_bang_requires_fail_pos`,
  `neg/d85_bang_requires_fail_transitive_neg` (экспортируемая функция).

### Связывание и вычисление

Команды и функция `calc` с тремя параметрами приведены в
[находке 64](296-spec-findings.md#64-связывание-аргументов-и-область-видимости-умолчания).
В каждой строке заменить только аргументы, каждый вариант проверять отдельно.

| Аргументы | Результат |
| --- | --- |
| `1`, затем отдельно `1, z: 5, y: 4` | Проверка и сборка успешны, вывод `123` и `145` |
| `1, 4`, `y: 4, 1`, `1, w: 4`, `y: 4` | Оба этапа отклонили каждую форму |
| `mark(1), z: mark(5), y: mark(4)` при `fn mark(n int) Io -> int { println(n); n }` | Строки `1 5 4 145` в порядке записи выражений, затем результат. Это один случай D484, №685 остаётся отдельной проверкой |

Для `const BASE int = 4` и `fn calc(x int, y int = BASE) -> int => x + y`
вызов `calc(3)` дал `7`. Отдельный модуль проверяет момент вычисления.

```nova
module functions.percall
fn mark() Io -> int { println(9); 2 }
fn calc(x int, y int = mark()) Io -> int => x + y
fn main() Io -> () {
    println(calc(1))
    println(calc(2, y: 3))
    println(calc(4))
}
```

Получены строки `9 3 5 9 6`. Указанное значение подавляет вызов `mark`.
При `fn calc(x int = 1, y int) -> int => x + y` проверка и сборка
отказали уже без вызова. В двух отдельных модулях с пустым `fn main() {}`
проверка приняла и `type GoodOrder(a int, b int = 3)`, и запрещённое
D482 объявление `type BadOrder(a int = 7, b int)` (№1096). Конструктор
не запускали. Вопрос D482 о позиционной передаче поля остаётся открытым.
Отдельно не проверены порядок параметров метода, сочетание последнего
блока с умолчанием. Свёртку вызова в умолчании см. в [находке 83](296-spec-findings.md#83-вызов-функции-времени-компиляции-остаётся-в-c).

### Сигнатуры и строгий режим

По каждому из 19 файлов `spec_tests/strict_effects/*.nv` выполнены
`nova check "$f"` и `nova check "$f" --strict-effects`. Без флага все
прошли. Наличие предупреждения из кода возврата не следует. С флагом
восемь `neg_*` дали `E_UNDECLARED_TRANSITIVE_EFFECT`, семь `pos_*` прошли.
Ещё четыре положительных файла воспроизвели №2137 на вызове `println`.
В копиях `pos_erasure_pure`, `pos_erasure_widening`, `pos_transitive_declared`
и `pos_transitive_handled` замена только `fn main() {` на
`fn main() Io -> () {` дала четыре успешных строгих проверки.
Пробный групповой `nova test` с флагом дал 3 успеха, 11 отказов и один
пропуск на выбранном подмножестве. Он учитывал ожидаемые отказы как сбои.

D62 и D448 сверены с обеими редакциями раздела о прямых и транзитивных
эффектах в `effects`. В `runtime` условия вставки очистки отделены от
правила учёта уже вставленного вызова. Для приватного вывода `Fail[E]`,
маркеров и подавления предупреждений здесь использован журнал решений.
Отдельного прогона этих трёх случаев не было.

## Промежуточный аудит главы

В RU и EN совпадают число разделов второго уровня (35), число подразделов
(23) и последовательность всех 21 путей `nova-example`. Команда из раздела
«Примеры главы» с путями рабочей главы дала 21 успешный результат на
0.1.17 в дереве релиза с добавленным `spec_pointer_bulk_example.nv`.
Повторы с адресными наборами не суммируются.

| Разделы по порядку RU и EN | Состояние |
| --- | --- |
| 1–9, от минимальных примеров до повторной привязки | Проверки выше, повторить незакрытые границы строк, чисел и привязок |
| 10–12, замыкания, тела и аргументы после скобок | Проверены основные формы, сохраняются ограничения D23 и находки 49–55 |
| 13–19, от операторов до сопоставления | Есть тематические пробы. Отдельно сопоставить видимость и объявления с `modules`, рекурсивные типы и `indirect` с журналом |
| 20–24, от методов до эффектов в сигнатуре | Открыты межмодульные случаи, границы параметров и перечисленные выше сочетания |
| 25–26, контракты и обработчики | Сверены с инструментальным журналом и `effects`. Ограничения ниже |
| 27–28, конкурентность, запреты | Сверены с `concurrency`, `effects` и `modules`. №2361 передан интегратору |
| 29, размещение и передача значений | Повтор на границе трёх слов и проверка прав на значение приведены ниже |
| 30, протоколы | Матрицы и открытые границы приведены ниже |
| 31, параметры типов и ограничения | Множества типов и выбор перегрузок проверены ниже |
| 32, преобразования | Проверки упаковки, методов и массивов приведены ниже |
| 33–35 | Тестовые блоки, паника и литералы коллекций проверены ниже |

Для приёмки нужна обратная сверка от каждого действующего правила к
обеим главам, включая правила без собственного заголовка. Совпадение
структуры и запуск примеров такой полноты не доказывают.

## Контракты и обработчики

Релизный бинарный файл и дерево 0.1.17 те же, что в проверке аргументов.
В Bash из корня релизных исходников прошли 15 результатов в режиме dev.

```bash
nova test spec_tests/conformance/{standalone/{spec_contract_example,effects_handler_example,spec_handler_result_example},d256_contract_self_field,d194_debug_contract_prefix_pos,neg/{d194_debug_on_decreases_neg,d194_debug_assert_bare_no_parens_neg,handler_interrupt_neg},contracts_{requires_fail,ensures_fail,record_invariant_fail,loop_invariant_fail},contract_msg_interp_pos,f3_contract_msg_violation,d61_effect_handler_direct_call}.nv --jobs 3 --full --toolchain clang
```

D24 и D421 сверены с руководством по контрактам. Проверены паники
предусловия, постусловия, инвариантов записи и цикла, форма сообщения,
префикс `#debug` и чтение поля в контракте метода (D256). Отдельно
не проверены все четыре встроенных запроса размера и элизия по SMT.
[Находка 65](296-spec-findings.md#65-состояние-изменяемого-параметра-в-old)
воспроизводит расхождение в примере с `old` из руководства.

### Проверки режимов

```nova
module functions.pre
fn twice(x int) -> int
    requires x > 0
=> x * 2
fn main() Io -> () { println(twice(0)) }
```

В каждом варианте после `nova check pre.nv` выполнить
`nova build --toolchain clang --contracts=checked pre.nv -o app`,
затем `./app`. Повторить с `--contracts=optimized`. Для двух последних
строк оставить в модуле только `main` с указанным оператором.
Каждый вариант прошёл проверку и сборку.

| Условие или оператор | checked | optimized |
| --- | --- | --- |
| `requires x > 0` | Паника, 101 | Паника, 101 |
| `ensures result > x` | Паника, 101 | Паника, 101 |
| `#debug requires x > 0` | Паника, 101 | Вывод `0`, код 0 |
| `#debug ensures result > x` | Паника, 101 | Вывод `0`, код 0 |
| `fn main() { assert(false) }` | Паника, 101 | Паника, 101 |
| `fn main() { #debug assert(false) }` | Паника, 101 | Код 0 |

Для обычного и отладочного предусловий замена `--contracts` на
`--mode dev` и `--mode release` дала те же результаты соответственно.

### Объявление, привязка и выход

Норму D61 §§6–10 и D87 сверили с началом главы `effects`. По D459
при объявлении операции требуется `fn`. В литерале обработчика
действует D434. В [программе находки 66](296-spec-findings.md#66-проверка-типа-interrupt)
операция `read() => 42` отклонена с `E_INCOMPLETE_HANDLER_OP_DECL`,
а `read() -> str => "hi"` с `E_HANDLER_OP_RETURN_TYPE_MISMATCH`.
Коды взяты из `nova check`. Обе сборки также отклонены.
Штатная `neg/handler_interrupt_neg` проверяет специальный запрет
`Supervisor`. Тип выхода и позицию `interrupt` проверяли отдельно
в находке 66. D23 при этом не пересматривали.

В отдельном модуле обе привязки действуют в одном теле. Проверка
и сборка в режиме `checked` прошли, программа вывела `23`.

```nova
module functions.bindings
type Left effect { fn read() -> int }
type Right effect { fn read() -> int }
fn main() Io -> () {
    ro a = effect Left { read() -> int => 2 }
    ro b = effect Right { read() -> int => 3 }
    ro v = with Left = a, Right = b { Left.read() * 10 + Right.read() }
    println(v)
}
```

### Дополнение к проверке методов и указателей

По результатам повторной проверки замечаний ревью на 0.1.17
добавлены [находка 67](296-spec-findings.md#67-область-применения-privfile)
по D307 и [находка 68](296-spec-findings.md#68-чтение-через-поле-типа-указателя)
по D216 и D483. В первой проверена применимость модификатора на методе
экземпляра внутри одного модуля. Во второй одинаковый отказ получен
для параметра и получателя. Прямой вызов метода результата фабрики
не воспроизвёл отказ Clang в контролях. Межпакетный доступ остаётся
отдельной проверкой.

## Конкурентность и ограничения эффектов

Oracle 0.1.17 Linux x86_64, `4010542fe1c2bfb200e45002a720f641009c6d34`.
Выполнены три адресных набора из корня релизных исходников.
Прошли 23, 14 и 5 результатов, всего 42 различных пути. Команды
ниже перечисляют те же файлы в порядке отчёта.

```bash
nova test --jobs 3 --full --toolchain clang \
  spec_tests/conformance/detach_effect_ok_test.nv \
  spec_tests/conformance/neg/d63_forbid_attr_comma_neg.nv \
  spec_tests/conformance/neg/d63_forbid_attr_second_neg.nv \
  spec_tests/conformance/neg/d63_forbid_attr_third_neg.nv \
  spec_tests/conformance/neg/d63_forbid_block_comma_neg.nv \
  spec_tests/conformance/neg/d63_forbid_block_second_neg.nv \
  spec_tests/conformance/neg/d63_forbid_block_third_neg.nv \
  spec_tests/conformance/neg/effect_row_forbid_in_fn_decl_neg.nv \
  spec_tests/conformance/d414_parfor_record_collect.nv \
  spec_tests/conformance/neg/f3_detach_requires_effect.nv \
  spec_tests/conformance/neg/exclusive_boundary_neg_parallel_for.nv \
  spec_tests/conformance/d75_canceltoken_nested_supervised.nv \
  spec_tests/conformance/neg/r1916_forbid_handler_install_neg.nv \
  spec_tests/conformance/standalone/d63_forbid_attr_multi_pos.nv \
  spec_tests/conformance/standalone/cancel_child_waits_leave_body.nv \
  spec_tests/conformance/standalone/d63_forbid_block_multi_pos.nv \
  spec_tests/conformance/standalone/d63_forbid_attr_next_attr_pos.nv \
  spec_tests/conformance/standalone/cancel_child_io_fs_waits_leave_body.nv \
  spec_tests/conformance/standalone/exclusive_full_forbid_pos.nv \
  spec_tests/conformance/standalone/effect_row_forbid_concrete_pos.nv \
  spec_tests/conformance/standalone/spec_channel_example.nv \
  spec_tests/conformance/standalone/r1916_forbid_runtime_barrier.nv \
  spec_tests/conformance/standalone/io_ready_wins_process_wait.nv
nova test --jobs 3 --full --toolchain clang \
  spec_tests/conformance/neg/effect_row_forbid_comma_neg.nv \
  spec_tests/conformance/neg/r1916_forbid_closure_neg.nv \
  spec_tests/conformance/neg/effect_row_propagation_forbid_neg.nv \
  spec_tests/conformance/neg/nvchan_select_mixed_families_neg.nv \
  spec_tests/conformance/neg/supervised_on_timeout_no_deadline.nv \
  spec_tests/conformance/neg/r1916_forbid_method_param_neg.nv \
  spec_tests/conformance/neg/r1916_forbid_protocol_neg.nv \
  spec_tests/conformance/standalone/effect_row_forbid_bound_pos.nv \
  spec_tests/conformance/standalone/nvchan_select_one_family.nv \
  spec_tests/conformance/standalone/m2211_2161_supervised_value_deadline.nv \
  spec_tests/conformance/standalone/r2342_on_timeout_precedence.nv \
  spec_tests/conformance/standalone/select_lone_arm_guard_false_open.nv \
  spec_tests/conformance/standalone/select_lone_arm_guard_true_open.nv \
  spec_tests/conformance/standalone/supervised_trailing_parfor_placement.nv
nova test --jobs 3 --full --toolchain clang \
  spec_tests/conformance/neg/mut_capture_in_spawn.nv \
  spec_tests/conformance/standalone/detach_consume_binding_moves_outer_mut_value.nv \
  spec_tests/conformance/standalone/nvchan_select_ready.nv \
  spec_tests/conformance/spawn_detach_consume_multivar_ok.nv \
  spec_tests/conformance/detach_consume_move_ok.nv
```

- D63. Девять файлов `d63_forbid_*` проверяют пробел в блоке и атрибуте,
  границу строки, запрет запятой и учёт второго и третьего эффекта.
  Файлы `r1916_*` разделяют статические запреты, включая установку
  обработчика, и панику при достижении запрещённой операции через
  косвенный вызов. Для D448 и D493 проверены конкретная строка,
  ограничение переменной строки и отказ на запрете в строке именованной
  функции. Из маркерного класса пробы проверяют `Exclusive`.
- D50, D71, D92, D414, D415, D503. Проверены эффект отделённого запуска,
  передача нескольких привязок, снимок независимого значения, запрет
  изменяемого захвата, сбор результатов и положение хвоста области.
  Одна проверка сбора записей не устанавливает порядок завершения
  произвольных итераций.
- D94. Проверены семейства каналов, смешивание, обе ветки приёма,
  `_ = rx`, готовность, ветка по умолчанию и условия одиночной ветки.
  Это не проверка прогресса для всех расписаний.
- D75, D408, D442, D449. Проверены вложенная область с токеном, обработчик
  срока и отказ при указании `on_timeout:` без срока. В `cancel_child_waits_leave_body`
  и `cancel_child_io_fs_waits_leave_body` проверяются другие операции.
  В `io_ready_wins_process_wait` вызов `Child.wait()` идёт под маской
  очистки после установки специальной синхронизации. Эти результаты
  не закрывают [находку 69](296-spec-findings.md#69-продолжение-после-структурно-прерванного-ожидания-процесса).
  Там отдельно приведены 18 запусков с прерыванием, шесть контролей
  раннего завершения и искусственный `Interrupted` без отмены.

В матрицу №2361 включены только варианты с локальным `consume child`
для `wait()` и прямым вызовом для `run()`. В предварительном примере
с `Ok(consume child)` в прямом теле также наблюдалось продолжение.
Создание команды через `Command.arg` внутри `spawn` отклонено с
`E_FIBER_UNSAFE_CALL`. Вариант с привязкой из образца внутри `spawn`
и вариант с отдельной функцией ожидания не прошли `D133-not-consumed`.
Они не дают результата для вложенного вызова `wait()`.

## Размещение и передача значений

Oracle 0.1.17 Linux x86_64, `4010542fe1c2bfb200e45002a720f641009c6d34`.
Сверены D488, D473, D32, D175, D326, D131, D432, D447 и D172 с обеими
редакциями `runtime` и `syntax`. Два набора из дерева релиза дали 12 и
8 успешных результатов. Первый включает позиции передачи агрегата
и вида байтов, запреты для `#realtime` и ограничения на `mut` и ссылки.
Второй охватывает разрешённый заём `#no_copy`, недопустимое второе
имя, уход значения из вызова, виды типа и сочетание с `consume`.

```bash
nova test spec_tests/conformance/{standalone/{d488_str_bytes_stack_descriptor,d488_sret_no_argument},d172_realtime_blocking_attrs,d326_fluent_value_stmt,d326_fluent_value_argpos,neg/{d172_realtime_via_fn_neg,d172_realtime_nogc_alloc_neg,d172_realtime_park_neg,d326_mut_arg_not_mutable_neg,d326_ref_escape_addr_self_neg,d326_ref_alias_overlap_mut_any_neg,d326_call_marker_removed_neg}}.nv --jobs 3 --full --toolchain clang
nova test spec_tests/conformance/d447_no_copy_second_name.nv spec_tests/conformance/neg/n_d447*.nv --jobs 1 --full --toolchain clang
```

### Порог передачи

Файлы проб расположены в пакете `functions`, имя файла соответствует
последнему компоненту имени модуля. В командах ниже `TMPDIR` указывает
на отдельный каталог сохранённых результатов сборки.

```sh
nova check sizes.nv
nova build --keep-artifacts --toolchain clang sizes.nv -o app
./app
grep -E 'read_three|read_four|read_small|read_large|bump_three|bump_four|copy_three|copy_four' "$TMPDIR"/*/*/module-functions.sizes.c
objdump -d "$TMPDIR"/*/*/module-functions.sizes.o
```

```nova
module functions.sizes
type Three value { mut a i64, b i64, c i64 }
type Four value { mut a i64, b i64, c i64, d i64 }
fn read_three(x Three) -> i64 => x.a
fn read_four(x Four) -> i64 => x.a
fn Three @read_small() -> i64 => @a
fn Four @read_large() -> i64 => @a
fn copy_three(x Three) -> ro Three => x
fn copy_four(x Four) -> ro Four => x
fn bump_three(mut x Three) { x.a += 1 }
fn bump_four(mut x Four) { x.a += 1 }
fn main() Io -> () {
    mut x = Three { a: 1, b: 2, c: 3 }
    mut y = Four { a: 4, b: 5, c: 6, d: 7 }
    ro a = copy_three(x)
    ro b = copy_four(y)
    bump_three(x)
    bump_four(y)
    println(read_three(a))
    println(read_four(b))
    println(x.read_small())
    println(y.read_large())
}
```

Вывод `1 4 2 5` по строкам. Для трёх слов C передаёт `NovaValue_Three`
в `read_three` и получателю `read_small`. Для четырёх — `NovaValue_Four*`
в `read_four` и получателю `read_large`. Обе функции `bump_*` получают
указатели. При замене `mut x Four` на `x Four` проверка отклоняет
запись с `E_READONLY_FIELD`, сборка тоже отказывает.

В возвращаемой позиции обе C-сигнатуры `copy_*` содержат структуру.
В объектном коде обе функции записывают результат по адресу из `%rdi`.
Старые значения в `a` и `b` сохраняются. Как и в
[проверке рантайма](296-runtime-coverage.md#локальные-алиасы-и-граница-передачи),
этого недостаточно для подтверждения выбора представления результата
именно на четвёртом слове. Расположение захвата долгоживущего замыкания
и другие платформы не измерялись.

### Права на переданное значение

Повторить проверку, сборку и запуск по командам выше с соответствующим
именем файла. При ожидаемом отказе проверить обе команды без запуска.

```nova
module functions.shared
type Cell { mut n int }
type Wrap value { cell Cell }
fn bump(mut c Cell) { c.n += 1 }
fn main() Io -> () {
    mut c = Cell { n: 6 }
    ro a = Wrap { cell: c }
    ro b = a
    bump(c)
    println(a.cell.n)
    println(b.cell.n)
}
```

Вывод `7` и `7`. Изменение общего объекта видно через обе копии записи.

```nova
module functions.distinct
type Pair value { mut a int, mut b int }
fn add(mut x int, y int) { x = x + y }
fn main() Io -> () {
    mut v = Pair { a: 2, b: 3 }
    add(v.a, v.b)
    println(v.a)
}
```

Разные поля дают `5`. Замена второго аргумента на `v.a` отвергнута
проверкой с `E_REF_ALIAS_OVERLAP` и сборкой.

```nova
module functions.affine
#no_copy type Counter value { mut n int }
fn bump(mut x Counter) { x.n += 1 }
fn main() Io -> () {
    mut x = Counter { n: 1 }
    bump(x)
    println(x.n)
}
```

После временной передачи `mut` исходная привязка доступна, вывод `2`.
Отдельный штатный тест `d447_no_copy_second_name` читает значение
после заимствования через параметр для чтения.

```nova
module functions.move
type Ticket consume { n int }
fn Ticket consume @take() -> int => @n
fn view(t Ticket) -> int => t.n
fn finish(consume t Ticket) -> int => t.take()
fn main() Io -> () {
    consume t = Ticket { n: 7 }
    println(view(t))
    println(finish(t))
}
```

Вывод `7` и `7`. Дополнительная строка `println(t.take())` после
`finish(t)` отклонена при проверке и сборке как использование
потреблённой переменной. Проверка не измеряет автоматическую очистку.

### Протоколы

Oracle 0.1.17 Linux x86_64, `4010542fe1c2bfb200e45002a720f641009c6d34`.
Из корня дерева релиза в Bash выполнены три набора. В успешных прогонах
37 разных путей (19, 6 и 12).

```bash
nova test spec_tests/conformance/{standalone/{spec_protocol_bound_example,fn_type_protocol_alias_mut_pos,p31_generic_protocol_bound_pos},pos_anon_protocol_bound,generic_consume_protocol_bound_ok,pos_user_protocol_static,d209_protocol_method_at_recv_mut,d142_protocol_literal_symmetry,pos_protocol_lit_{basic,dispatch,closure_capture,method_name_shadowing,multi_method},neg/{neg_protocol_lit_unknown,neg_protocol_lit_static_method,neg_protocol_lit_missing_method,neg_protocol_lit_call_undefined,fn_type_protocol_alias_mut_neg,generic_consume_protocol_bound_missing_impl_neg}}.nv --jobs 3 --full --toolchain clang
nova test spec_tests/conformance/{d268_opt_in_conformance_impl,d72_generic_bound_protocol,m_embvt_protocolbox_embed_callarg_ok,standalone/fn_type_protocol_variance_pos,neg/{fn_type_protocol_variance_neg,neg_protocol_param_embed_incomplete}}.nv --jobs 3 --full --toolchain clang
nova test spec_tests/conformance/{neg,standalone}/fn_proto*.nv --jobs 3 --full --toolchain clang
```

| Правило | Проверка и граница |
| --- | --- |
| D53, D72, D209, D143 | Анонимное ограничение, статическая функция, режим получателя. Пропущенный `@` даёт `E_PROTO_METHOD_NEEDS_AT`. [Снятая форма](296-spec-findings.md#20-анонимный-протокол-теряет-вызов-метода) и [сигнатуры](296-spec-findings.md#21-результат-метода-при-проверке-протокола) проверены отдельно. |
| D145, D183 | Для `Detailed` с `use Measured` и `@extra` сумма `x.size() + x.extra()` дала 8, без реализации `extra` отказ E7301. Цикл, поздний `use` и повтор метода из двух источников дали соответственно `E_PROTOCOL_EMBED_CYCLE`, `E_PROTOCOL_EMBED_AFTER_METHOD`, `E_PROTOCOL_EMBED_DUPLICATE`. Два разных метода приняты. |
| D142, D186, D268 | Литерал с `size() => 7` дал 7, пустой отвергнут. Верная подпись с `#impl(Measured)` перед методом дала 7, результат `str` вместо `int` дал `E_IMPL_SIGNATURE_MISMATCH`. [Тело по умолчанию](296-spec-findings.md#70-реализация-по-умолчанию-в-обобщённом-вызове) проверено с обязательным методом и без него. |
| D497, D448 | Взять протоколы из [находки 71](296-spec-findings.md#71-покрытие-результата-функции-в-слоте), определить `fn read(x Detailed) -> int => x.size()`, `fn accept(f fn(Measured) -> int) -> () {}`, вызвать `accept(read)`. Только эта пара из четырёх отвергнута при проверке и сборке (E7301). Результат функции и сборка с конкретным типом разобраны в находках 71–73. |

Вложенные `fn_proto_method_*` проверяют типы внутри сигнатуры метода.
Границы проверки D497 и D464 приведены в волне 40.
Открыты все сочетания строк эффектов и список нескольких протоколов в `#impl`.

**Открытый сбой группового запуска.** Вторая команда сначала дала
SIGSEGV в объединённом запуске. Имя в отчёте не устанавливает причину.
Команда `nova test spec_tests/conformance/d268_opt_in_conformance_impl.nv --jobs 1 --full --toolchain clang`
дала 1/1, повтор второй команды дал 6/6. При повторении сбоя локализовать
минимальную группу. Ниже журнал первого запуска с относительными путями.

```text
Toolchain: clang, mode=Dev, jobs=3, paths=[spec_tests/conformance/d268_opt_in_conformance_impl.nv, spec_tests/conformance/d72_generic_bound_protocol.nv, spec_tests/conformance/m_embvt_protocolbox_embed_callarg_ok.nv, spec_tests/conformance/standalone/fn_type_protocol_variance_pos.nv, spec_tests/conformance/neg/fn_type_protocol_variance_neg.nv, spec_tests/conformance/neg/neg_protocol_param_embed_incomplete.nv]
warning: orphan doc-comment (`///`) before `}` -- no record field follows it (D104 rev-2). span: Span { start: 2611, end: 2643, file_id: 122 }
warning: orphan doc-comment (`///`) before `}` -- no record field follows it (D104 rev-2). span: Span { start: 2611, end: 2643, file_id: 122 }
warning: orphan doc-comment (`///`) before `}` -- no record field follows it (D104 rev-2). span: Span { start: 2611, end: 2643, file_id: 122 }
PASS           spec_tests/conformance/m_embvt_protocolbox_embed_callarg_ok
PASS           spec_tests/conformance/neg/fn_type_protocol_variance_neg  # (negative)
PASS           spec_tests/conformance/d72_generic_bound_protocol
PASS           spec_tests/conformance/neg/neg_protocol_param_embed_incomplete  # (negative)
RUN-FAIL       spec_tests/conformance/d268_opt_in_conformance_impl  # [MERGED CU, 1188 файлов] файл-виновник НЕ определён (нет однозначного кадра в SEGV-стеке — нужен NOVA_DIAG_SEGV-совместимый crash или уникальный `nova_fn_...` кадр) | exit=-1 (0xFFFFFFFF), убит сигналом SIGSEGV(11) |   PASS: matrix: sum-тип |   PASS: matrix: вложенный []T |   PASS: iterator без len — ленивый источник собирается в []T |   PASS: пустой вход → пустой []T (канал закрывается parent-tx, дренаж None сразу) |   PASS: один элемент |   PASS: completion order: все результаты присутствуют, порядок не гарантирован | кандидаты: d268_opt_in_conformance_impl.nv, a_q3_println_debug_record.nv, … [обрезано: 600 из 870 символов; полностью — NOVA_DEBUG_RUN_DUMP=1]
PASS           spec_tests/conformance/standalone/fn_type_protocol_variance_pos

===== SUMMARY =====
RUN-FAIL       spec_tests/conformance/d268_opt_in_conformance_impl  # [MERGED CU, 1188 файлов] файл-виновник НЕ определён (нет однозначного кадра в SEGV-стеке — нужен NOVA_DIAG_SEGV-совместимый crash или уникальный `nova_fn_...` кадр) | exit=-1 (0xFFFFFFFF), убит сигналом SIGSEGV(11) |   PASS: matrix: sum-тип |   PASS: matrix: вложенный []T |   PASS: iterator без len — ленивый источник собирается в []T |   PASS: пустой вход → пустой []T (канал закрывается parent-tx, дренаж None сразу) |   PASS: один элемент |   PASS: completion order: все результаты присутствуют, порядок не гарантирован | кандидаты: d268_opt_in_conformance_impl.nv, a_q3_println_debug_record.nv, … [обрезано: 600 из 870 символов; полностью — NOVA_DEBUG_RUN_DUMP=1]

PASS: 5  FAIL: 1
error: 1 test(s) failed
```

### Параметры типов и ограничения

Команды и версия приведены в [находке 74](296-spec-findings.md#74-ограничения-двух-перегрузок-свободной-функции).
Пары кодов ниже относятся к проверке и сборке. Программы с указанным
выводом завершились с кодом 0.

- D16, D72, D88, D499. Для `type Source[T] protocol { @read() -> T }`,
  `type Box { width int }` и `fn Box @read() -> int => @width` функция
  `fn take[G Source[T], T](b G, other T) -> T => b.read()` и та же
  функция с `[T, G Source[T]]` дали 0/0 и вывод `7` при
  `println(take(Box { width: 7 }, 1))`. Обратная граница для умолчания
  проверена в [находке 75](296-spec-findings.md#75-ссылка-на-последующий-параметр-в-типе-по-умолчанию).
  Вывод по всем путям тела, сочетание ограничения и умолчания,
  ограничение эффектом и выбор форм с `consume` здесь не проверялись.
- D464, D84. Один кандидат после фильтра должен победить. При отсеве
  всех требуется назвать нарушенное ограничение (для протокола
  `E_BOUND_NOT_SATISFIED`), при двух равноправных кандидатах сообщить
  неоднозначность. В №2366 три исхода неразличимы по диагностике.
  Отдельный опыт с двумя `pick(x T)`, различающимися только
  ограничениями, остановился на `E_DUPLICATE_DECL` (1/1). Он не проверяет
  отбор при вызове.
- D310. При `type First set int | f64`, `type Second set First | int | bool`
  и `fn pick[T Second](x T) -> int => 1` аргументы `7` и `true` дали
  0/0 и вывод `1`. Для `"s"` получены 1/1 и `E_TYPE_NOT_IN_SET`.
  Из `spec_tests/conformance/neg` взяты отдельные программы с заменой
  имени модуля. Обе `type_set_cycle_*.nv` дали `E_TYPE_SET_CYCLE`,
  `member_not_concrete.nv` — `E_TYPE_SET_MEMBER_NOT_CONCRETE`,
  `multiple_sets.nv` — `E_MULTIPLE_TYPE_SETS` вместе с `E_READONLY_COERCE`.
  Во всех четырёх случаях 1/1.

### Преобразования типов

Сверены [RU](../../spec/conversions.ru.md) и [EN](../../spec/conversions.md)
с D54, D73 (имена конструкторов), D55, D489, D491, D429, D496
и D500. На Oracle 0.1.17 Linux x86_64
`4010542fe1c2bfb200e45002a720f641009c6d34` из дерева релиза в Bash
прошли 12 и 6 проверок соответственно.

```bash
nova test spec_tests/conformance/{neg,standalone}/d496_*.nv --jobs 2 --full --toolchain clang
nova test spec_tests/conformance/{neg,standalone}/d429_1_*.nv --jobs 2 --full --toolchain clang
```

Для отдельных проб команды из [находки 76](296-spec-findings.md#76-упаковка-результата-метода-в-сумму)
с именем исходного файла `c32attr.nv`. В каждой строке заменить атрибут,
типы вариантов и тело функции независимо от других строк.

```nova
module functions.c32attr
#coerce
type Boxed enum
    | Number(int)
    | Other(str)
fn wrap(n int) -> Boxed => n
fn main() Io -> () {
    match wrap(7) {
        Number(v) => println(v)
        _ => println("other")
    }
}
```

| Атрибут суммы | Типы в порядке записи | Выражение | check | build | Код и вывод |
| --- | --- | --- | --- | --- | --- |
| Нет | int, str | `n` | 1 | 1 | — |
| Есть | int, str | `n` | 0 | 0 | 0, 7 |
| Нет | int, str | `7` | 0 | 0 | 0, 7 |
| Нет | i64, f64 | `7` | 0 | 0 | 0, 7 |
| Есть | f64, str | `n` | 1 | 1 | — |
| Есть | f64, str | `n as f64` | 0 | 0 | 0, 7 |
| Есть | int, int | `n` | 1 | 1 | — |
| Нет | int, int | `Boxed.Number(n)` | 0 | 0 | 0, 7 |

Все три отказа проверки дали E7301. Вывод `7` отличает ветку `Number`
от `Other`. В обобщённом примере находки 76 одиночный переход
`fn wrap(b Holder[int]) -> ro int => b` с `println(wrap(b))` дал
0/0 и вывод `7`. Совмещение двух неявных шагов отвергнуто.
Выбор между несколькими перегрузками с разными парами D429,
все числовые границы и стоимость упаковки здесь не измерялись.

D500, №1983. Из `neg/tbd1_fixarr_slice_boundary_neg.nv` взяты
`fn show(t []u8) -> int => t.len() as int` и
`ro h [4]u8 = [1, 2, 3, 4]` в `fn main() Io -> ()`.
Прямой `show(h)` и отдельная привязка `ro boxed []u8 = h` дали
1/1 с E7301. Для `ro boxed []u8 = [h[0], h[1], h[2], h[3]]`
вызов `println("${show(boxed)}")` дал 0/0 и вывод `4` при коде 0.
Отказ при прямом вызове не доказывает проверку времени жизни.

## Тестовые блоки

D30 задаёт имя, D26 и D13 описывают `assert`, D348 задаёт исходы теста.
D89 и D304 отделяют ожидания изолированного процесса. Для разделов
33–35 использован опубликованный Oracle 0.1.17 Linux x86_64,
`4010542fe1c2bfb200e45002a720f641009c6d34`. Запуски выполнены через
`nova-heavy-slot`. В отдельном дереве релиза для каждого файла из
`spec_tests/conformance/standalone` выполнены `nova check <путь>` и
`nova test <путь> --jobs 2 --full --toolchain clang` по одному пути за раз.

Пример главы `spec_test_block_example.nv` прошёл обе команды (0/0).
Для каждой строки ниже создать отдельный файл с `module standalone.probe`
и строкой `test "probe"`, дополненной приведённым окончанием.
Имя модуля в опыте совпадало с именем файла. Коды относятся к командам,
а не к отдельному вызову `nova build`.

| Окончание | check | test | Наблюдение |
| --- | --- | --- | --- |
| `panics "eed" { panic("Needle") }` | 0 | 0 | Подстрока внутри сообщения |
| `panics "" { assert(false) }` | 0 | 0 | Пустой шаблон принимает панику утверждения |
| `panics "needle" { panic("Needle") }` | 0 | 1 | RUN-FAIL, регистр различается |
| `panics "eed" { assert(true) }` | 0 | 1 | RUN-FAIL, ожидалась паника |
| `{ panic("Needle") }` | 0 | 1 | RUN-FAIL обычного теста |
| `panics { panic("Needle") }` | 1 | 1 | Требуется строковый литерал после panics, тело не исполнялось |

Отрицательные строки намеренно дают отказ. Матрица не проверяет
отмену, `exit`, вышедший `throw`, повторное использование процесса,
применение `panics` как имени или работу селекторов.

Запущен `nova-oracle-0.1.17-linux-x86_64/nova`, SHA-256
`6de86ab3940050cfc4850305ebe130c2021987bfccaf9581877663ea7018c0c0`.
Отдельно не проверялись `with Fail`, выход за границы и переполнение.
Версия v0 [грамматики](../../spec/nova.ungrammar#L93) отражает парсер Карины.
В TestDecl пока нет `panics` из D348. Расхождение передано интегратору.

## Паника и диагностика

D13 и D314 задают границу паники и обработку выхода. Условия D437
о точке возникновения и передаче прочитаны с поправками D462 и D463.
На том же Oracle 0.1.17 через общий слот проверены шесть программ.
Каждая дала 0 при проверке и сборке. Каждая запускалась с `text` и
`json` по [командам находки 77](296-spec-findings.md#77-место-паники-при-нарушении-assert).
Коды и потоки проверялись отдельно.

- Для `assert(true)` вместо строки 4 код 0, stdout содержит `cleanup`,
  stderr пуст. Для `assert(false)`, `panic("probe34")` и `throw "probe34"`
  очистка также напечатала `cleanup`. Различие поля `site` см. в реестре.
- В короткой цепочке ниже оба запуска завершились с кодом 101.
  Начало отказа указано на строке 5. Три точки передачи находятся
  на строках 3, 4, 5, включая преобразование через `!!`.
  Значение `trace_dropped` равно 0.

```nova
module functions.b34trace2
fn step0() -> Result[int, str] { Err("leaf-error") }
fn step1() -> Result[int, str] { ro v = step0()?; Ok(v + 1) }
fn step2() -> Result[int, str] { ro v = step1()?; Ok(v + 1) }
fn outer() Fail -> int { ro v = step2()!!; v }
fn main() Io -> () { println(outer()) }
```

- Для длинной цепочки продолжить до `step18` по одной функции на строку
  с вызовом предыдущей, в `outer` вызвать `step18()!!`. В обоих режимах
  код 101, место отказа на строке 21. Из 19 точек сохранены строки
  6–21 по порядку. В тексте `3 earlier frames dropped`, в JSON
  `trace_dropped` равно 3.

Проверки не охватывают все виды отказа, повторный бросок из обработчика,
доступ к `report()`, подавленные отказы и отсутствие переменной окружения.
Значения `kind` в D462 не определяют состав `FailureKind` в D463.
Форма `assert(condition, message)` и паника под `with Fail` также не
проверялись этой выборкой. Текстовая отметка `(?)` в обеих цепочках
поставлена и на строке с `!!`. Строка создания `Err` в след не входит.

## Литералы коллекций

Сверены D55 с поправкой №842 о пользовательских типах, D60, D108,
D450 и D489. D450 задаёт конструктор и делает `insert_new`
необязательным. В старых перечнях D55 и D108 ещё названы три
обязательных метода или `with_capacity`. Указание D108 на ограничение
непустого раскрытия не описывает проверенные случаи Oracle 0.1.17.

В том же слоте, на том же бинарном файле выполнены отдельные
`nova check <файл>`, `nova build --toolchain clang <файл> -o app`,
после успешной сборки `./app`. Для каждой пробы из примера главы
заменить модуль на `functions.<имя файла без расширения>` в пакете
`functions`. Выводы даны в порядке строк. Знак «—» означает отсутствие
запуска.

| Изменение | check | build | Код и вывод |
| --- | --- | --- | --- |
| Только модуль | 0 | 0 | 0, `2 2` |
| `#from_fields`, `Counted[str, str]`, `{first: "a", second: "b"}` | 0 | 0 | 0, `2 2` |
| Вместо двух пар `[]` | 0 | 0 | 0, `0 0` |
| Добавить копию `insert` под именем `insert_new` с прибавлением 10 | 0 | 0 | 0, `2 20` |
| Убрать параметр конструктора и присвоить `requested: 0` | 1, E_FROM_PAIRS_NO_CTOR | 1 | — |
| Заменить вторую пару на отдельное число | 1, cannot mix map and array syntax | 1 | — |

Функция `fn mark(n int) Io -> int { println(n); n }` и значение
`Counted[int, int]` из `[mark(1): mark(2), mark(3): mark(4)]`
дали 0/0 и при запуске 0 с выводом `1 2 3 4 2 2`. Первые четыре
строки проверяют порядок и число вычислений этих выражений.
Последние две показывают аргумент конструктора и два вызова вставки.

### Раскрытие карты и аргумент конструктора

Для [программы находки 78](296-spec-findings.md#78-возврат-литерала-карты-из-функции)
заменить выражение справа от `ro b HashMap[str, int]` на каждую
из следующих форм. В пяти случаях коды проверки, сборки и запуска
равны 0. В сгенерированном `module-functions.b35cap*.c` найти
комментарий `SRC` с целевым литералом и проследить константу
`__nova_arg_src0` через `__nova_bind_cap` в вызов `static_new`
именно для `b`. Две правые колонки получены из stdout.

| Выражение | Аргумент cap | Длина | Сумма значений |
| --- | --- | --- | --- |
| `["x": 9]` | 1 | 1 | 9 |
| `[...e, "x": 9]` | 9 | 1 | 9 |
| `[...a, "y": 2]` | 9 | 2 | 9 |
| `[...a, "x": 9]` | 9 | 1 | 9 |
| `[...a, ...other]` | 16 | 1 | 9 |

В этом срезе [реализация](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/compiler-codegen/src/desugar.rs#L397-L400)
добавляет к числу явных пар 8 на раскрытие. Числовое правило
для раскрытий в D450 не задано. Вопрос передан владельцу. Физическая
вместимость хранилища не измерялась. Порядок обхода по сумме не выводится.

В отдельном `main` с тем же `a` и печатью каждого значения `b`
литералы `[...a]`, `[...a, "x": 9]`, `["x": 7, "x": 9]` дали 0/0
и при коде 0 соответственно `7`, `9`, `9`. В последнем случае
проверка предупредила о повторе ключа. Отдельно не проверялись
NaN, приватность `insert_new`, раскрытие массивов и отказ для `{}`.

### Число вычислений источника раскрытия

В той же программе оставили печать `called` в начале `produce`.
Проверили прямой вызов и раскрытие в правой части привязки `b`.
Во всех шести случаях проверка, сборка и исполнение дали 0.
Каждый вывод начинается с единственной строки `called`.

| Завершение тела produce | `produce()` | `[...produce(), "y": 2]` |
| --- | --- | --- |
| `ro outmap HashMap[str, int] = ["x": 7]; outmap` | `1 7` | `2 9` |
| `mut values HashMap[str, int] = ["x": 7]; values` | `1 7` | `2 9` |
| `HashMap[str, int].new()` | `0 0` | `1 2` |

При прямом возврате литерала ошибка сборки возникает и без раскрытия
(находка 78, №2370). Число вызовов для этой формы не измерено.
Отдельных проб нет для пары перед раскрытием, пользовательского типа
с единственным раскрытием, вставки без `insert`, вывода типа без аннотации,
завершающей запятой и проверки диапазона ключей по D489.

## Обратная сверка

[Указатель по решениям](296-syntax-reverse.md) связывает журнал,
обе редакции и проверки. В нём отдельно перечислены пропуски,
смежные главы, расхождения реализации и открытые вопросы.

## Встраивание и числовые методы

Волна 36 дополняет [пробы D412](#отдельные-пробы-d412) и строку
[числовых методов](296-syntax-coverage.md#L344). Для §3–4 прочитаны D412 и поправки о каталогах,
NFC, фильтрах, строках и объединении. Для §14 источник порядка операндов
и границ `clamp` — [D74](../../spec/decisions/08-runtime.md#L2356).
Сигнатуры сверены с [математическими методами](../../std/src/runtime/math.nv),
[целочисленным методом](../../std/src/prelude/protocols.nv#L877)
и [методом f64](../../std/src/runtime/defaults.nv#L214).
Для разбора строки применена [поправка D178](../../spec/decisions/08-runtime.md#L4784)
с уточнениями [округления](../../spec/decisions/08-runtime.md#L4789) и [f32](../../spec/decisions/08-runtime.md#L4802). Сверены [грамматика и сигнатуры](../../std/src/runtime/float_parse/door.nv).

Oracle 0.1.17 Linux x86_64, тег `oracle-v0.1.17`,
`4010542fe1c2bfb200e45002a720f641009c6d34`. SHA-256 исполняемого файла
`6de86ab3940050cfc4850305ebe130c2021987bfccaf9581877663ea7018c0c0`.
Отдельные модули `functions.v36<имя>` в пакете `functions`, тело в
`fn main() Io -> ()`. Последовательно через `nova-heavy-slot` выполнены
`nova check <файл>`, `nova build --toolchain clang <файл> -o app`,
при успехе `./app`. Первая пара чисел — коды проверки и сборки.
Все приведённые запуски завершились с кодом 0. Для `large` только проверка.

### Встраивание

Рядом с исходниками созданы `a36/sub/x` с байтами `abc` без переноса,
`a36/.note.example` с байтами `xx` и символическая ссылка `a36/link`
на `sub/x`. Для `large` в отдельном каталоге `many36` один файл из
16 777 217 нулевых байтов.

| Проба | Действие | Коды | Вывод или диагностика проверки |
| --- | --- | --- | --- |
| normal | Длина `embed_dir("a36")` | 0/0 | `1`, W_EMBED_DIR_SYMLINK_SKIPPED |
| dir | `hidden: true`, длина и `has` для `link`, `.note.example`, `sub/x` | 0/0 | `2 false true true`, W_EMBED_DIR_SYMLINK_SKIPPED |
| glob | Длины при `glob: "*.example"` без и с `hidden: true` | 0/0 | `0 1` |
| large | `embed_dir("many36").len()` | 0/— | W_EMBED_DIR_LARGE |
| size | `ro a = embed("a36/sub/x")`, длина и вместимость | 0/0 | `3 3` |
| copy | `mut a = embed("a36/sub/x")`, затем `a[0] = 90`, первые байты результата и нового `ro b = embed("a36/sub/x")` | 0/0 | `90 97` |
| readonly | Та же запись при `ro a` | 1/1 | E_READONLY_CONTENT |
| missing | `embed("a36/lost")` | 1/1 | E_EMBED_NOT_FOUND |
| kind | `embed_dir("a36/sub/x")` | 1/1 | E_EMBED_NOT_A_DIR |
| hidden | `ro flag = true`, затем `embed_dir("a36", hidden: flag)` | 1/1 | E_EMBED_DIR_BAD_ARG |

Изоляция записи не доказывает размещение в памяти. Передача через
`consume`, рост копии, точное равенство порогу и порог числа файлов
здесь не проверялись. [Удаление файла](../../spec/decisions/03-syntax.md#L12834) как причина
пересборки следует из D412. В этой волне оно не измерялось.
`EmbeddedDir.new`, `merge`, `paths` и `entries` здесь не проверялись.
Для `get` см. [отдельные пробы](#отдельные-пробы-d412).

### Математические методы и разбор строк

| Проба | Действие | Коды | Вывод или диагностика проверки |
| --- | --- | --- | --- |
| math | При `x = 3.0`, `y = 4.0` вывести `x.hypot(y)` и `y.atan2(x) > 0.0` для f32, затем f64 | 0/0 | `5 true 5 true` |
| angle | При `x = 0.0`, `y = 1.0` типа f64 вывести `y.atan2(x) > 1.5`, `x.atan2(y) == 0.0`, `(x * x + y * y).sqrt()` | 0/0 | `true true 1` |
| mixed | `x.hypot(y)` при `x f32` и `y f64` | 1/1 | E_IMPLICIT_NARROWING |
| clamp | Для `x i8 = 3` и `y uint = 8` вывести `x.clamp(4, 7)`, `y.clamp(4, 7)`, `x.clamp(1, 7)` | 0/0 | `4 7 3` |
| floats | Для `a f32 = 3.0` и `b f64 = 8.0` вызвать `clamp(4.0, 7.0)` | 0/0 | `4 7` |

В `parse` и `parse32` коды 0/0. В каждом `match` ветвь `Ok(v)`
печатала значение, ветвь `Err(_)` печатала `err`. Для обоих типов
`"+.5"`, `"5."`, `"-1E+2"`, `"1e-500"` дали `0.5 5 -100 0`,
а `" 1"` дала `err`. Для f64 дополнительно `"1.25e1"` дала `12.5`,
а `""`, `"nan"`, `"inf"`, `"0x1p3"`, `"1_0"`, `"1,5"`, `"1e309"`,
`"-1e309"` дали `err`. Для f32 ошибки получены на `"1e39"` и `"-1e39"`.
Варианты ошибок по знаку сверены с библиотекой. Пробы не различают
их и не проверяют однократное округление на границе между двумя f32.

Отдельно не проверялись смена локали, показатель без цифр,
пробелы внутри и в конце строки и типизированная граница другого
типа для `clamp`. Константа `f64.PI` описана в D74 и реализована
в [проверке типов](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/compiler-codegen/src/types/mod.rs#L11908)
и [генераторе C](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/compiler-codegen/src/codegen/emit_c.rs#L62269).
В 17 пробах она не использовалась.

## Имена, документация и модификаторы

Волна 37 охватывает §15–17 на срезе Oracle 0.1.17
`4010542fe1c2bfb200e45002a720f641009c6d34`.

- [D83](../../spec/decisions/03-syntax.md#L5188) запрещает использовать
  зарезервированное слово как имя. [D348](../../spec/decisions/09-tooling.md#L3678)
  прямо допускает `panics` как идентификатор вне позиции после имени
  теста. Перечень D83 нельзя воспроизводить целиком как действующий
  словарь. Для словесных операторов остаётся открытой находка 44.
- [D104](../../spec/decisions/03-syntax.md#L6527) задаёт позицию `//!`
  после строки модуля и импортов, до первого объявления.
  [Пример в том же блоке](../../spec/decisions/03-syntax.md#L6629)
  размещает комментарий перед `module`. В главе показана позиция из
  правила. Пример требует согласования. [Поправка](../../spec/decisions/03-syntax.md#L6571)
  определяет две формы для полей и вариантов. Для атрибута перед
  модулем см. [D101](../../spec/decisions/07-modules.md#L2336)
  и [совместное применение](../../spec/decisions/03-syntax.md#L6689).
- [D241](../../spec/decisions/03-syntax.md#L11800) задаёт порядок
  `consume value priv`. В шапке [фикстуры](../../spec_tests/conformance/d241_type_modifier_order.nv#L3)
  ещё стоит `value` перед `consume`. Её положительные формы с `priv`
  сами по себе не проверяют взаимное положение этих двух модификаторов.
- [D99](../../spec/decisions/07-modules.md#L2144) задаёт позицию и грамматику
  условий. [D495](../../spec/decisions/07-modules.md#L2251) уточняет отбор
  функций. В [карте модулей](296-modules-coverage.md#L134) отдельно проверено
  затенение импорта. При интеграции 42.18 потребуется повторить проверки
  для принятой грамматики и сверить обе пары глав.
- [D443](../../spec/decisions/02-types.md#L3227) разбирает `use` по позиции.
  Для обычного поля см. [находку 60](296-spec-findings.md#60-обычное-поле-с-именем-use).
  Снятие резервирования требует согласовать примеры в D39 и D83.

### Проверки волны 37

Бинарный файл и SHA-256 те же, что в волне 36. Через `nova-heavy-slot`
по одному файлу выполнены `nova test <файл> --jobs 2 --full --toolchain clang`
для восьми файлов из `spec_tests/conformance`. В каждом отчёте
один PASS. Для отрицательных проверок это ожидаемый отказ.

- `d83_keywords_not_identifiers.nv`, `d104_doc_comment_syntax.nv`,
  `d104_rev2_field_variant_doc.nv`, `d241_type_modifier_order.nv`.
- `neg/d104_rev2_doc_both_forms_neg.nv`, `neg/d104_rev2_trailing_doc_on_fn_neg.nv`,
  `neg/d241_priv_consume_neg.nv`, `neg/d241_priv_value_neg.nv`.

Отдельные пробы в пакете `functions` запускаются
[командами находки 79](296-spec-findings.md#79-несколько-условий-на-функции).
Имя файла состоит из префикса `w37`, имени пробы и `.nv`. В первой
серии 38 файлов. Коды проверки и сборки совпали во всех случаях.
Все собранные программы завершились с кодом 0. Если не указано иное,
`fn main() Io -> () { println(7) }` только подтверждает запуск.
Результаты `nova doc` получены отдельно.

| Область | Проверка и сборка прошли | Ожидаемые отказы на обоих этапах |
| --- | --- | --- |
| D83, D348, D443 | `names` складывает `if_guard` и `panics`, `context` складывает `use`, `bench`, `raw`. Обе печатают `7`. В `control` поле `input`, в `usefield` чтение `w.use.total` даёт `7` | `field`, `realfield` с полями `if`, `in`, `local` с `ro if`, `param` с параметром `for` |
| D104 | `docfirst` с `/// Returns seven.` над `#cfg(target_os = "linux")` перед функцией даёт в JSON её описание `Returns seven.` | `cfgfirst` с комментарием между атрибутом и функцией, `inside` с `//!` в теле, `onlocal` с `///` на локальной привязке, `both` и `trailing` с E_DOC_BOTH_FORMS и E_DOC_TRAILING_ON_DECL |
| D99, D495 | `modcfg` и `twomod` перед модулем, `feature` с условием из §16, `cfg` с двумя `answer()` для Linux и Windows. В двух последних вызов `answer()` дал `7`, хотя Windows-версия в `cfg` возвращает строку вместо целого | `expr` с `#cfg` внутри выражения, `dup` с двумя активными функциями одной сигнатуры (E_DUPLICATE_DECL) |
| D241 | `vp` с `value priv` | `pc`, `pv`, `vc` с `priv consume`, `priv value`, `value consume priv` дали E_MODIFIER_ORDER |

В `full` и `cp` запись `export type Handle consume value priv { id int }`
с `value` и без него не имеет потребляющего метода. Оба отказа вызваны
`D133-empty-consume`. Это не проверка успешной сборки типа с тремя
модификаторами.

В `shadow` локальное объявление `ro int = "seven"` и печать `int` дали
0/0 и `seven`. Проверка и `nova lint` не предупредили о затенении.
[D83](../../spec/decisions/03-syntax.md#L5256) ожидает предупреждение.
[D125](../../spec/decisions/08-runtime.md#L3833) ограничивает область
`W_PRELUDE_SHADOW` верхним уровнем. Этот код не приписан локальной пробе.

Для `attr` с `#doc "Summary."` перед модулем и `//! Details.` после
него в JSON получены `summary` и `description` с соответствующим текстом.
В `before` с `//! Module summary.` перед модулем описание также принято.
В `merge` перед функцией стоят четыре строки с текстом
`//// Ordinary.`, `///   First.`, `///`, `///     Nested.`. В JSON
получены `First.` и `Nested.`. Результат рендера не измеряет отступы
внутреннего представления. Остальные случаи см. в находках 79–82.

### Изолирующие проверки волны 37

В серии `z37` теми же командами проверены 29 файлов. В 18 случаях
проверка, сборка и исполнение дали 0. В семи случаях проверка и сборка
дали 1. Остальные четыре файла без `main` прошли проверку и обработку
`nova doc`, при компоновке отсутствовал символ `nova_fn_main_impl`.
Контроли для №2353, №2377–2379 приведены в находках 79–82.

- В `full` и `cp` после объявления типа добавлен
  `fn Handle consume @close() -> () { () }`. Обе формы
  `consume value priv` и `consume priv` теперь собраны, вывод `7`.
  В `vc` и `pc` тот же метод не снимает E_MODIFIER_ORDER.
- В `path` тип `Account` имеет метод `fn Account @read() -> int => @total`.
  При `type Wrap { use Account }` и `ro w = Wrap { use: a }`
  вызов `w.use.read()` дал `7`. Замена на `w.read()` в `short`
  дала E7320. Это проверяет именно отсутствие делегирования
  для простого типа. Граница `use Vec[T]` из D443 не измерялась.
- В `prec` условие `target_os = "linux" || target_os = "windows" && target_os = "macos"`
  сохранило доступность `answer()` на Linux, вывод `7`. В `featureon`
  при `NOVA_FEATURES=legacy` функция под `#cfg(feature = "legacy")`
  вызвана с результатом `7`. В `featureoff` с пустым значением переменной
  проверка отклонила вызов с `undefined identifier`. Суффиксы файлов,
  флаг `--features`, отдельный приоритет отрицания, ранжирование
  перегрузок и отбор методов здесь не проверялись.
- В `shadow` с именем `count` вместо `int` также напечатано `seven`.
  Проверка `lint` для этого контроля не проводилась.

## Вариативные параметры, вычисление при компиляции и выходы из цикла

Волна 38 сверена по Oracle 0.1.17 Linux x86_64,
`4010542fe1c2bfb200e45002a720f641009c6d34`.

- [D69](../../spec/decisions/03-syntax.md#L5057) задаёт форму параметра,
  совместное использование элементов и раскрытий, передачу массива
  и вывод типа. [D102](../../spec/decisions/03-syntax.md#L6080) задаёт
  границу значений по умолчанию. Умолчание перед набором и
  [запрет именования набора](../../spec/decisions/03-syntax.md#L6144)
  сверены по D102 без отдельного запуска.
- [D199](../../spec/decisions/03-syntax.md#L8600) прочитан до конца.
  [Ветвления, рекурсия и смешанные параметры](../../spec/decisions/03-syntax.md#L8732),
  [предел глубины](../../spec/decisions/03-syntax.md#L8781) и
  [циклы](../../spec/decisions/03-syntax.md#L8834) уточняют первоначальный
  перечень допустимых тел. [Специализация](../../spec/decisions/03-syntax.md#L8899),
  [вызов через значение](../../spec/decisions/03-syntax.md#L8954) и
  [возврат замыкания](../../spec/decisions/03-syntax.md#L8984) различаются.
  Для представления типов учтены [составные типы](../../spec/decisions/03-syntax.md#L9080)
  и [именованные типы](../../spec/decisions/03-syntax.md#L9156).
  Для обобщённых функций учтены [вывод из ожидаемого типа](../../spec/decisions/03-syntax.md#L9241)
  и [явные типы для замыкания](../../spec/decisions/03-syntax.md#L9276).
- [D485](../../spec/decisions/03-syntax.md#current-d485) задаёт ближайший
  цикл, общий тип выходов, передачу контекста и владения. Граница
  `return` в ветви `match` по D23 остаётся отдельным вопросом владельца.

### Адресные проверки волны 38

В каталоге релизного набора `spec_tests/conformance` для каждого файла
отдельно выполнено `nova test <файл> --jobs 2 --full --toolchain clang`.
Получено по одному PASS для `d69_variadic_params.nv`,
`standalone/d69_nested_variadic_of_pos.nv`, `d199_const_fn_comptime.nv`
и файлов `neg/d199_effect_in_body_neg.nv`, `neg/d199_non_const_arg_neg.nv`,
`neg/d199_param_mut_conflict_neg.nv`. В последних трёх случаях это
подтверждает отказ на данных носителях. В частности, проверка аргумента
в `d199_non_const_arg_neg` относится к инициализатору `const`.

Для отдельных программ применены [команды находки 83](296-spec-findings.md#83-вызов-функции-времени-компиляции-остаётся-в-c).
В серии `v38` было 70 файлов. Проверка и сборка отклонили 26, ещё
два прошли проверку и не собрались. Из 42 запущенных программ 40
завершились с кодом 0, две с кодом 101. Последние две описаны в
находке 83. Для обеих серий использован `nova-heavy-slot`.

### Вариативные аргументы

Вызовы в `main` печатают результат `pack`. Для раскрытия используется
`ro xs = [2, 3]`. Функция собирает десятичные цифры слева направо.

```nova
fn pack(...items []int) -> int {
    mut n = 0
    for x in items { n = n * 10 + x }
    n
}
```

| Вызов или изменение | Проверка и сборка | Вывод или отказ |
| --- | --- | --- |
| `pack()`, `pack(1, 2, 3)`, `pack(...xs)` | 0/0 | `0`, `123`, `23` |
| `pack(1, ...xs, 4)`, `pack(...xs, ...xs)` | 0/0 | `1234`, `2323` |
| `fn relay(...args []int) -> int => pack(...args)`, вызов `relay(...xs)` | 0/0 | `23` |
| Добавить первым параметром `lead int`, начать с `n = lead`, вызвать `pack(1, ...xs, 4)` | 0/0 | `1234` |
| `pack(xs)`, `pack("bad")`, `pack(...1)`, раскрытие массива строк | 1/1 | E7301 |
| Обычный параметр `items []int`, вызов `pack(xs)` | 0/0 | `23` |
| Тот же параметр, вызов `pack(...xs)` | 1/1 | Раскрытие допустимо только для вариативного параметра |

При замене параметра на `...items int`, добавлении следующего
параметра или умолчания `= []` получены отказы 1/1 даже без вызова.
Вывод обобщённого типа рассмотрен отдельно в находке 87.

### Вычислимые тела и пределы проверки

В `v38comit` опущенный аргумент дал `21`, но в C остался вызов
`scale(7)` (находка 83). Форма `make_id[int]()` сверена по D199
V4.5 Ф.4 без отдельного запуска.

Вызовы внутри `println` для `if`, `match`, изменяемой локальной
переменной, локальной константы и вызова другой функции дали
0/0 и вывели соответственно `7`, `3`, `7`, `24`, `22`.
Формы с `for i in 0..n`, `while` и `loop` при `n = 5`
вывели `10`, `5` и `5`. Эти результаты подтверждают вычисленное
значение. Момент вычисления установлен только для отдельно разобранных
вызовов по сгенерированному C. Вызов `make_adder(5)` с результатом
`-> const fn(int) -> int` и телом `|x| x + n` вернул функцию,
которая на аргументе 3 дала 8. Сигнатура `fn scale(const x int) Io -> const int`
отклонена с E_CONST_FN_EFFECT_IN_SIGNATURE. В пробе передачи
`fn identity[T](const x T) -> const T => x` в `apply_i` проверка и сборка
остановились на E_READONLY_COERCE при возврате `x`. Она не проверяет
вывод параметра типа из ожидаемой сигнатуры.

### Выходы из цикла

В серии `v38l` прошли проверку и сборку и вывели `7` простой
`loop { break }`, два вложенных цикла с раздельными выходами и
цикл с переносом строки после `break` перед числом. Отдельно проверены
выходы в инициализаторе с ожидаемым `u8` и без него, в аргументе,
операнде и последнем выражении функции. В трёх пробах с двумя
выходами использованы `if flag { break }; break 2`,
`if flag { break 2 }; break 3` и `if flag { break 2 }; break "bad"`.
Все эти восемь файлов дали 1/1 с E_STMT_SEP_MISSING. Тот же результат
дали `break` со значением в `for`, в `while`, во вложенном `for`
внутри `loop` и форма `continue 2`. До сопоставления типов выходов
проверка не дошла. Передача владения результатом не измерена.
См. [находку 16](296-spec-findings.md#16-значение-цикла-loop).

### Контроли волны 38

В серии `y38` проверены ещё 65 файлов. Шесть дали 1/1, 22 дали 0/1,
37 дали 0/0. Из них 36 завершились с кодом 0, деление на ноль
в `y38cdiv` дало 101. Четыре повторных запуска тех же программ
с аргументами `a b` дали код 0 и вывод `3 9` вместо `1 3`.

- D69. [Находка 87](296-spec-findings.md#87-вывод-типа-вариативного-параметра)
  разделяет отказ вывода типа, отказ раскрытия и ошибку Clang при явном
  задании типа. Контроли с обычным массивом и конкретным вариативным
  параметром дали `2`.
- D199. В находках 83–86 разделены локальная и модульная константы,
  псевдоним, значение функции, ввод через `args().len()` и передача
  ввода в обычный параметр. В находке 88 проверены цели трёх вызовов
  во всех единицах трансляции каждой сборки. Численный результат сам
  по себе не подтверждает свёртку или специализацию.
- D280. Для `type Pair value { left int, right int }` размер и выравнивание
  равны `16 8` (`v38creflect`), без `value` получены `8 8` (`y38heapsize`).
  Это измерения Linux x86_64 для одной пары полей.

## Массивы и раскрытие записей

Волна 39 связывает §18 и §35 обеих редакций. В §31 квадратные скобки
различают параметры типа и массивы. Условия передачи фиксированного
массива как временного вида описаны отдельно в §32 (D500).

- [D27](../../spec/decisions/03-syntax.md#L867) задаёт хранение по месту,
  копирование при присваивании и возврате, передачу через `mut`, контроль
  границ и точную длину. Размерности следуют порядку индексов.
- [D239](../../spec/decisions/02-types.md#L15890) отождествляет `[]T`
  с `Vec[T]`. Для кортежного элемента учтена [поправка №24](../../spec/decisions/03-syntax.md#L905).
- [D440](../../spec/decisions/03-syntax.md#L1001) различает получение
  адреса и разыменование. Время жизни указателя контролирует вызывающий.
- [D60](../../spec/decisions/03-syntax.md#L4844) допускает несколько
  раскрытий динамических массивов. Для записи действуют пункты 4–5
  и [граница отложенной формы](../../spec/decisions/history/rejected.md#L654).
  Пункт 1 допускает «совпадающее множество полей», но пункт 5
  уточняет «в MVP — строго тот же тип». В главе указан предел пункта 5.
  Пример с двумя раскрытиями в пункте 2 не доказывает допустимости
  такой записи. Проверку карты из находки 78 сюда не переносим.
- [D144](../../spec/decisions/02-types.md#L7886) задаёт общий буфер
  среза и исходного массива до роста среза. Для индексирования учтены
  D238, D240 и требование D470 к синтаксису диапазона в §13.

### Проверки волны 39

Oracle 0.1.17 Linux x86_64, исходники `4010542fe1c2bfb200e45002a720f641009c6d34`,
SHA-256 бинарного файла `6de86ab3940050cfc4850305ebe130c2021987bfccaf9581877663ea7018c0c0`.
Через `nova-heavy-slot --targeted` в релизном `spec_tests/conformance`
для каждого файла отдельно выполнено `nova test "$f" --jobs 2 --full --toolchain clang`.
По одному PASS получили `d27_fixed_array.nv`, `d440_fixarr_len_ptr.nv`,
`neg/d440_fixarr_unknown_method_neg.nv` и `d60_spread_literals.nv`.

В серии `v39` по [командам находки 89](296-spec-findings.md#89-повторение-элемента-фиксированного-массива)
проверены 38 отдельных программ. Четыре получили 1/1, семь — 0/1.
Из 27 собранных программ 23 завершились с кодом 0, четыре с кодом 101.
В таблице приведены окончания имён после `v39`.

| Программы | Условие | Проверка и сборка, наблюдение |
| --- | --- | --- |
| copy, field, ret | Изменить первый элемент копии `[1,2]` после присваивания, чтения поля и возврата из `echo(x [2]int) -> [2]int` | 0/0, везде `1 9` |
| inout | Присвоить 9 первому элементу через `mut a [2]int` | 0/0, у вызывающего `9` |
| flat, matrix, jag | `a[1][2]` для `[2][3]int`, `a[1][1]` для `[2][2]int` и `[[1],[2,3]]` | 0/0, `6`, `4`, `3` |
| tuple, slice | `[](int, int).new()`, запись через `a[1..3]` | 0/0, длина 0, во второй пробе исходный элемент и длина среза `9 2` |
| short, long, spread | Один, три элемента или `[...x]` в позиции `[2]int` | 0/1, отказ генератора по длине или раскрытию |
| oob, write, vbad, vwrite | Чтение и запись по индексу 2 при длине 2 для `[2]int` и `[]int` | 0/0, четыре паники с кодом 101 |
| read, bad | Чтение `*int` в `unsafe` от `ro` и прямой вызов `a.ptr().read()` от `mut` вне блока | 0/0, оба вывели `1` |
| mix, vec | `[0,...a,2,...a,4]` при `a = [1]` и изменение копии `[...a]` для `a = [1,2]` | 0/0, элемент с индексом 3 и длина `1 5`, исходный и изменённый элементы `1 9` |
| pun, miss | `{ ...a, y }` при `y = 8` и `{ x: 1 }` без обязательного `y` | 0/0, `8` и 1/1, `E_MISSING_FIELD_IN_LITERAL` |

Остальные 16 программ разобраны в находках 89–93. Раздельно учтены
№2397–2399, №2400 для раскрытия, №2401 для обратного присваивания
и №2402 для аннотации указателя. Смешанный литерал `v39wrong`
относится к №1015. В серии `v39` не измерены вместимость среза
и отделение при росте. Порядок индексов не доказывает
физической раскладки. Срок жизни указателя и удержание ссылок при
сборке мусора этими программами не проверялись.

**Коллизия формулировок.** [D440](../../spec/decisions/03-syntax.md#L1026)
требует `unsafe` для `p.read()` и `p.write(v)`, тогда как
[D216](../../spec/decisions/02-types.md#L11715) явно допускает оба
в безопасном коде. Приём `v39bad` не классифицирован как дефект.
Для правил отдельных операций §18 отсылает к §22.

### Контроли волны 39

На том же бинарном файле выполнены 12 программ серии `y39` по командам
находки 89. Девять дали 0/0 и завершились с кодом 0. Три отклонены
при проверке и сборке. Десять программ разобраны в находках 89–93.
В №2402 подтверждена запись через аннотированный указатель.

- `y39vec`. Для `mut a = [1,2]` после `mut b []int = [...a]` и
  `b[0] = 9` первые элементы `a` и `b` равны `1` и `9`.
- `y39detach`. Для `mut a = [1,2,3]` срез `mut b = a[1..2]` имеет
  вместимость 1. После `b.push(5)` и `b[0] = 9` получены `a[1] == 2`
  и `b[0] == 9`. До роста совместное использование проверено в `v39slice`.

## Линейность перегрузок и вложенные функции

Волна 40 дополняет §30 и §31. Программа с двумя одинаковыми результатами
может показать допустимость вызова, но по её выводу нельзя определить,
какая из двух реализаций выбрана.

- [D464, пункты 1–5](../../spec/decisions/10-overloading.md#L886)
  разрешают пару с одинаковыми протокольными ограничениями. Выбор
  по режиму предшествует сравнению линейности. Разные позиции вектора
  могут не дать единственного победителя.
- [D464, пункты 6–7](../../spec/decisions/10-overloading.md#L917)
  фиксируют форму по объявленному ограничению вызывающего и распространяют
  `#impl(P)` на имя метода. Равенство поведения на обычном типе
  обеспечивает автор пары.
- [D497, пункт 9](../../spec/decisions/02-types.md#L21200)
  распространяет пункты 1–4, 6 и 8 на вложенные пары разрешимых
  функциональных типов. Для неразрешимых частей действует пункт 7.
  Это отличается от сравнения параметра самого метода, имеющего тип
  функции, по пункту 2. Отдельная проверка внешней строки эффектов
  функции относится к пункту 5.

### Проверки волны 40

Для серий `v40` и `y40` использованы [команды находки 94](296-spec-findings.md#94-линейный-аргумент-обычной-обобщённой-функции)
под `nova-heavy-slot`, с `NOVA_MULTI_TU_JOBS=2` и `CARGO_BUILD_JOBS=2`.
Исполняемый файл тот же, что в волне 39. Для каждой пробы задан отдельный
модуль. В основной серии 36 файлов, из них 17 дали 0/0 и код запуска 0,
19 дали 1/1.

- `v40plain` с `pick[T](x T)` на целом аргументе вывел `7`.
  Для линейного `Handle` см. находку 94. Сочетания с
  `pick[T consume](x T)` дали `D156-strict-forget`, в том числе
  без вызова (`v40empty`). Эта диагностика не устанавливает выбор
  перегрузки. В `v40cross` кроме неё получен `E_OVERLOAD_AMBIGUOUS_MODE`.
- В `v40idfree`, `v40idbound`, `v40idpair` параметр передаёт владение.
  Для `fn echo[T](consume x T) -> T => x`, варианта с `[T consume]`
  и обоих объявлений вместе вызов `echo(7)` дал 0/0 и `7`.
- Группы `v40direct`, `v40nested`, `v40deep`, `v40result` сопоставлены
  в находке 95. Восемь дополнительных программ с однобуквенными именами
  протоколов отклонены с `E_TYPE_NAME_TOO_SHORT`. Они не доказывают
  проверку вложенных сигнатур.

В серии `y40` из 21 программы 19 дали 0/0 и код запуска 0.
Отказы 1/1 получены в `y40basebad` (находка 95) и `y40cross`.
Семь положительных проверок вложенных типов и прямого контроля
сопоставлены с отказом в находке 95.

Для `echo` выше номер после `__ov` обозначает позицию объявления
с нуля в списке перегрузок. См. регистрацию и поиск по позиции в
[генераторе Oracle 0.1.17](https://github.com/nv-lang/nova/blob/4010542fe1c2bfb200e45002a720f641009c6d34/compiler-codegen/src/codegen/emit_c/generic_overload_mono.rs#L35-L106).
В `target/.nova-cache/modules/*/source/module-functions.<имя>.c`
сверены именно вызовы с `4echo__ov`. Все восемь программ напечатали
`7`. В первом столбце результатов форма `[T]` объявлена первой,
во втором — второй.

| Аргумент или объявление вызывающего | Сначала `[T]` | Сначала `[T consume]` | Выбор |
| --- | --- | --- | --- |
| `echo(7)` | v40idpair, 0 | y40order, 1 | `[T]` |
| `echo(Handle { id: 7 })` | y40pair, 1 | y40flip, 0 | `[T consume]` |
| `fn relay[T](consume x T) -> T => echo(x)`, `relay(7)` | y40narrow, 0 | y40callerplain, 1 | `[T]` |
| Та же функция с `[T consume]` | y40wide, 1 | y40callerwide, 0 | `[T consume]` |

Для `fn duo[T, U](consume x T, consume y U) -> (T, U) => (x,y)`
и формы `[T consume, U consume]` по отдельности и вместе получены
0/0 и `1 2` на `duo(1,2)` (`y40one`, `y40both`, `y40dom`).
В паре вызвана первая форма `duo__ov0`. Для `[T consume, U]`
и `[T, U consume]` (`y40cross`) получена неоднозначность
`E_OVERLOAD_AMBIGUOUS_MODE`. Кандидаты перечислены, сообщение называет
режимы параметров, хотя режимы одинаковы. Взаимодействие разных режимов
с линейностью, вызов через `#impl` и вложенные строки эффектов не измерены.

## Вывод по использованию и время жизни вида

Волна 41 дополняет §31–32 на том же Oracle 0.1.17. Условия запуска
совпадают с волной 40. В серии `v41` шесть программ дали 0/0 и завершились
с кодом 0, восемнадцать получили 1/1.

- [D499](../../spec/decisions/02-types.md#L21355). Для `mut v = Vec.new()`
  использование через `v.push(7)`, ветвь с истинным или ложным условием,
  вложенные условия, цикл, передачу в параметр `[]int` и возврат из
  функции с результатом `[]int` не устраняет `E_GENERIC_CTOR_UNTYPED`
  (`push`, `branch`, `dead`, `block`, `loop`, `arg`, `ret` после `v41`).
  В двух последних случаях есть и `E7301`. В `unused` обращение к длине
  не определяет элемент. В `conflict` ветви добавляют `7` и `"x"`.
  Отказ уже на конструкторе не доказывает проверку конфликта двух мест.
  В `known` с явным `Vec[int]` и двумя последовательными вызовами
  `push` строка отвергнута с `E7301`. В `typed` повторён контроль `explicit` с тем же результатом. Для `ann` и `explicit`
  см. находку 96. Сравнение и присваивание в типизированный слот
  не измерены.
- [D500](../../spec/decisions/02-types.md#L21442), №1983. Вызов
  `fn read(x []int) -> int => x[0]` с локальным `[2]int`, полем того же
  типа и результатом `make() -> [2]int` отвергнут с `E7301`
  (`v41argdirect`, `v41argfield`, `v41argtmp`). Литерал `[1,2]`
  в `v41argowned` дал `1`. Функция `make` не запускалась, число
  вычислений не измерено.
- Для `mut a [2]int = [1,2]` в серии `v41fixed` чтение длины через
  параметр `[]int` отклонено (`direct`), явная копия `[a[0],a[1]]`
  дала `2` (`copy`). При точном параметре `[2]int` результат `2` как
  с конкурирующей формой `[]int`, возвращающей `3`, так и без неё
  (`exact`, `alone`). При отказе отдельного преобразования это не
  доказывает приоритет между двумя применимыми кандидатами.
  Передача в `mut` и возврат фиксированного массива как `[]int`
  дали `E7301` (`write`, `return`). Для `escape` с возвратом параметра
  `[]int` есть также `E_READONLY_COERCE`. Ни один отказ не доказывает
  анализ времени жизни или проверку захватов.

Из девяти файлов `y41` восемь дали 0/0 и код запуска 0,
`y41single` дал 1/1. Пять проверок конструктора описаны в находке 96.
Для `mut v []int` и инициализаторов `[]int.new()` или `[]` добавление
элемента дало длину 1 (`alias`, `lit`). При `mut v Vec[int] = Vec.new()`
как без добавления, так и с `push` только внутри `if false` длина 0
(`empty`, `dead`). Граница модуля, параметры замыкания и временные
значения без привязки по D499 отдельно не проверены. Вывод `1`
в `v41argowned` подтверждает приём литерала без фиксированной
аннотации. Он не подтверждает преобразование из `[2]int`.

## Итоговая сверка синтаксиса

Волна 42. Oracle 0.1.17 Linux x86_64, исходники
`4010542fe1c2bfb200e45002a720f641009c6d34`, SHA-256 бинарника
`6de86ab3940050cfc4850305ebe130c2021987bfccaf9581877663ea7018c0c0`.
Для каждого файла отдельно выполнены `nova check FILE` и
`nova build --toolchain clang FILE -o OUT`. Из 23 программ 13 отклонены
обеими командами, 10 собраны, девять завершились с кодом 0, одна с 101.
В локальном каталоге `scratch-opencode/296/check017` журналы `a42log`
и `b42log` соответствуют сценариям `audit42.sh` и `audit42b.sh`.

| Решение | Проверка и предел вывода |
| --- | --- |
| D45 | `fn answer() -> int { 42 }` даёт 42, без аннотации обе команды выдают `E_MISSING_RETURN_TYPE`. |
| D117 | Для вектора из двух элементов `xs.len()` даёт 2. Чтение `xs.len` в аргументе и в привязке типа int отклонено с `E_FIELD_MODULE_PRIVATE`. |
| D249, D250, D410 | Для `"aé"` получены 3 байта и 2 символа, второй байт 195. Цикл вывел a и é. Срез 1..3 дал é, 2..3 вызвал панику (101). Целый индекс, `len()` и `as_chars()` отклонены с `E_STR_NO_INT_INDEX`, `E_STR_NO_LEN` и `E_UNKNOWN_METHOD`. Оба поиска é дали Some(1), здесь единицы смещения неразличимы. |
| D254 | Истинны `"A" < "a"`, `"a" < "aa"`, `"z" < "é"`. Смена локали не проверялась. |
| D469 | Находка 97. Семь отказов на сигнатуре и позиционный контроль с выводом 42. Семантика именованных компонентов не измерена. |
| D499, D500 | См. волну 41. Правило о типе литерала 42 сверено по п. 5 D499. Отдельного замера сужения нет. |
| D85, D158, D196 | Из §24 дана ссылка на правила в главе об эффектах. Фикстуры ниже проверяют возврат, объявление Fail, инициализацию consume и тело defer. Конверсия ошибок отдельно не измерена. |

В релизном дереве прошли 14 отдельных вызовов
`nova test FILE --jobs 2 --full --toolchain clang` из `spec_tests/conformance`
(ниже без расширения .nv).

- `d117_size_accessors_call`, `d249_str_coordinate_model`, `d250_chars_iter`,
  `d254_str_byte_compare`, `neg/d45_missing_return_type_literal_neg`.
- `d85_question_return`, `d85_bang_requires_fail_pos`, `neg/d85_try_in_fail_fn_neg`,
  `neg/d85_bang_requires_fail_option_neg`, `neg/d85_bang_requires_fail_result_neg`.
- `d196_consume_scope_init_forms`, `d196_form2_in_result_fn`,
  `d158_failable_defer_body`, `neg/d158_defer_fail_no_sig_neg`.

В обеих редакциях проверен 21 пример. Все вставки совпадают с рабочими фикстурами.
20 файлов совпадают побайтово с релизом, `standalone/spec_pointer_bulk_example.nv`
в релизном дереве отсутствует. Исполнение примеров учтено в прежней волне.
В этой серии не повторялись семь наблюдений 0.1.16 о многострочном выводе,
унарном плюсе, пропуске типа и инициализатора, изменяемой привязке,
затенении, контексте замыкания и блоке с единственным return.

## Волна 45. Строки и виды массивов

| Решение | Носитель и граница проверки |
|---|---|
| D251 | `d251_str_surface.nv` проверяет разбиение в обоих направлениях, остаток, отсутствие разделителя, обрезку краёв, удаление аффиксов, поиск, замену, ширину дополнения и границы UTF-8. Значения подстрок не доказывают отсутствие копирования. |
| D262 | `d262_slice_ops.nv` проверяет разрез внутри массива, ограничение числа элементов, вид всего массива и пустой случай для первого и последнего элементов. Дополнительные пробы различают запись в общий буфер и отделение при росте. |

[Поправки D251](../../spec/decisions/03-syntax.md#L12022) задают ленивое
разбиение. В [поиске](../../std/src/runtime/string/search.nv) метод
`split_ascii_whitespace` использует пробел и байты 9–13, а `lines` возвращает
массив. Для ASCII в [библиотеке](../../std/src/runtime/string/transform.nv)
действуют `trim_ascii`, `trim_ascii_start`, `trim_ascii_end`. Форма `trim`
относится к [Unicode](../../std/src/unicode/category.nv). В старом перечне
D251 остались `trim` для ASCII и `pad_left` / `pad_right` вместо
`pad_start` / `pad_end`. Переименования закреплены в [D178 V3](../../spec/decisions/08-runtime.md#L4891).

[Поправка D410 к D262](../../spec/decisions/03-syntax.md#L11838) заменила
`as_slice` на `slice` для обоих получателей. [Реализация видов](../../std/src/collections/vec/views.nv)
задаёт вместимость по длине. [Адаптеры](../../std/src/collections/vec_lazy/core.nv)
возвращают `BoxIter[Self]`. Сбор результата в массив показывает порядок
и состав групп, но не измеряет момент вычисления и число выделений памяти.

### Результаты на Oracle 0.1.17

Исходники `4010542fe1c2bfb200e45002a720f641009c6d34`. SHA-256 бинарника
`6de86ab3940050cfc4850305ebe130c2021987bfccaf9581877663ea7018c0c0`.
Обе фикстуры прошли по отдельности через `nova test FILE.nv --jobs 2 --full --toolchain clang`.
Для восьми проб `nova check FILE.nv` и `nova build --toolchain clang FILE.nv -o BIN`
дали 0. Запуски через `timeout 5 BIN` сведены ниже. Числа в выводе разделены
пробелами вместо переводов строк. Исходный массив во всех пробах срезов — `[1, 2, 3]`.

| Проба | Наблюдение | Код выхода |
|---|---|---|
| `t45unicode` | Строка é между двумя U+00A0 с импортом `std.unicode`. Длины в байтах после `trim()`, `trim_ascii()` и у первого слова после `split_ascii_whitespace()` равны `2 6 6`. | 0 |
| `t45words` | В `" a  b "` два слова. В `"a,,b,"` четыре части по запятой. Вызов `"é".get(0..1).is_none()` дал `true`. | 0 |
| `t45cap` | Вместимости обеих частей `split_at(2)`, затем `first_n(2)` и `last_n(2)` равны `2 1 2 2`. | 0 |
| `t45edge` | Элемент, длина остатка и его первый элемент для `split_first()` дали `1 2 2`, для `split_last()` — `3 2 1`. При аргументе −1 обе длины `first_n` и `last_n` равны 0. | 0 |
| `t45view` | После `mut w = v.slice()` и `w[0] = 9` получены `v[0] == 9` и `w.cap() == 3`. После `w.push(4)` и `w[0] = 7` получены `v[0] == 9` и `w[0] == 7`. | 0 |
| `t45lazy` | С импортом `std.collections.vec_lazy` после `collect()` ширина последней группы `chunks(2)` и число групп `chunks_exact(2)` равны 1. Первый элемент первой группы `rchunks(2)` и второго окна `windows(2)` равен 2. Окон ширины 4 нет. | 0 |
| `t45split` | `split_at(4)` вызвал панику в `views.nv:92` по условию `0 <= i && i <= @len`. | 101 |
| `t45zero` | `windows(0)` вызвал панику в `core.nv:452` по условию `n > 0`. | 101 |

Локальные материалы в `scratch-opencode/296/check017` — журнал `run45final`,
программы `src/p296/functions/t45*.nv`, файлы `t45*.ck`, `t45*.bd` и `t45*.out`.
Оба предварительных запроса сняты до получения слота. После двух независимых
ревью добавлены проверки вместимости, отрицательной длины и состава остатка.

## Волна 54. Верификация и сериализация

Oracle 0.1.18 Linux x86_64, исходники `24f0ed6d3bc88a801b9f497b14ef4a74513f265a`,
SHA-256 бинарника `68aecc7653d8e750cf7d442443cb510be286a996f72dfa6ddd12bfaf4d1936e7`.
Clang, `NOVA_MULTI_TU=1`, до двух заданий под `nova-heavy-slot`.
Для каждой фикстуры отдельно `nova test <путь> --jobs 2 --full --toolchain clang`.
Тройки для отдельных программ означают коды `nova check`, `nova build --toolchain clang`
и запуска. Прочерк означает пропуск стадии.

- D110. [Фикстура ghost](../../spec_tests/conformance/d110_ghost_state_bindings.nv)
  прошла. В теле `main` после `ghost ro saved = 7` вызов `println(1)`
  дал 0/0/0 и вывел 1. Замена аргумента на `saved` дала 1/–/–
  с сообщением о чтении вне ghost. В описании D110 остались `let` и `var`.
  В главе приняты обозначения `ro` и `mut` из примера и фикстуры.
- D111. Прошли `spec_tests/conformance/assert_static_fail.nv`,
  `spec_tests/conformance/contracts_assume_fail.nv` и обе фикстуры
  `spec_tests/soundness/{assert_static_unverified_warn,assume_trust_introduced_warn}.nv`.
  При `assert_static 1 == 1` и `assume true` получены 0/0/0 и предупреждения
  `assert-static-unverified` и `trust-introduced`. С `#trusted` осталось
  только первое. Релизное стирание и доказательство SMT не проверялись.
- D112. В `assert_static forall i in 0..3 : i >= 0` и при замене на
  `exists` получены 0/1/–. Генератор разрешает кванторы только в контрактах.
  В `requires forall i in 0..xs.len() : xs[i] >= 0` и с `exists` получены
  0/0/0. Вызов с `[1, 2]` вернул длину 2. Проверку ложного условия это не доказывает.
- D113. `#must_verify_module` перед `module`, `#unverified` перед
  `fn demo() -> int => 7` и оба вместе дали 0/0/0. Это проверка формы.
  Принудительный отказ при недоказанном контракте не измеряли.

D382, D435, D436. Без запроса генерации `#serde(typo)` даёт 1/–/–
и `E_SERDE_BAD_ATTRIBUTE`. Пять объявлений без `#impl` дали 0/0/0,
включая конфликты из таблицы ниже. С `#impl(Serialize)` без импорта
все пять отклонены с `E_UNKNOWN_PROTOCOL`. Эти отказы не проверяют атрибуты.

После `import std.encoding.serde.{Serialize}` и с `#impl(Serialize)`
получены следующие результаты. В успешных случаях `main` печатает 7.
Он не вызывает кодек.

| Тип Sample и атрибуты | Стадии | Наблюдение |
|---|---|---|
| Запись с `allow_unknown`, поле `key int` с `rename = "id", alias = "old"` | 0/0/0 | Атрибуты приняты |
| Та же запись с дополнительным полем `id int` | 1/–/– | `E_SERDE_WIRE_NAME_COLLISION` |
| Запись с `key int` и `allow_unknown, deny_unknown_fields` | 1/–/– | `E_SERDE_UNKNOWN_FIELD_POLICY_CONFLICT` |
| Сумма `Empty \| Item(int)` с `tag = "kind", content = "data"` | 0/0/0 | Атрибуты приняты |
| Та же сумма только с `content = "data"` | 1/–/– | `E_SERDE_CONTENT_WITHOUT_TAG` |

При запуске тестов непосредственно в `std/src/encoding/serde` четыре
файла дали `E_METHOD_REDEFINITION` до исполнения
([находка 104](296-spec-findings.md#104-повторное-определение-jsonvalueserialize-при-запуске-тестов-serde)).
Во внешнем модуле прошли обе копии с импортом протоколов и функций.
В `field_attrs_test.nv` проверены имена, пропуск, оба вида умолчания,
псевдоним, отказ на неизвестном поле и разрешение лишнего поля.
В `tagging_test.nv` проверены внутренняя и соседняя метки, включая
неизвестный вариант. Несколько псевдонимов у одного поля и недоступные
режимы автоматического вывода отдельно не проверялись.

## Волна 55. Параметры получателя и метода

[D119](../../spec/decisions/02-types.md#L5517). Oracle 0.1.18 и окружение
волны 54, `nova-heavy-slot`, Clang, до двух заданий. Отдельно прошли
[обобщённая запись](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/spec_tests/conformance/d119_method_level_type_params.nv)
и [методы Option и Result](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/spec_tests/conformance/d119_option_result_method_level_generic.nv)
с `nova test <файл> --jobs 2 --full --toolchain clang`. В первом файле
проверены также результаты `u8` и `uint`. В отдельных программах ниже
использованы определения `D119Box[T]`, `.new`, `@map[U]` и `@replace[U]`
из первой фикстуры. Во всех случаях `ro w = D119Box[int].new(5)`.
Тройки обозначают проверку, сборку и запуск по правилам волны 54.

| Выражение | Стадии | Наблюдение |
|---|---|---|
| `w.inner` | 0/0/0 | 5 |
| `w.replace("hello")` и `w.replace[str]("hello")` | обе 0/0/0 | Поле результата равно `hello` |
| `w.replace[int]("hello")` | 0/1/– | Clang отклоняет передачу `const nova_str` в параметр `nova_int` |
| `w.count[str]()` при `@count[U]() -> Option[U] => None` | 0/0/0 | `is_none()` вернул `true` |
| `w.count()` с последующим `a.is_none()` | 0/1/– | Генератор сообщает `E_CODEGEN_TYPE_UNKNOWN` на `is_none` |

Вариант `@count[U]() -> int => 7` отклонён с `E_UNUSED_PREFIX_TYPEVAR`
при обоих способах вызова. Он не проверяет вывод по результату.
Пример D119 с `x + "!"` даёт `E_STR_CONCAT_PLUS`. В фикстуре релиза
использована интерполяция `"${x}!"`.

В программе с интерполяцией вызовы `w.map{|x| x * 2}`,
`w.map{|x| x.to_str()}`, `b.map{|x| "${x}!"}` на втором результате
и `w.map{|x| x + 3}` дали 0/0/0. Напечатаны поля первого, третьего
и четвёртого результатов — `10`, `5!`, `8`. В `module-functions.y55chain.c`
четыре вызова и три определения `method_map` для пар (int, int),
(int, str), (str, str). Первый и последний вызовы используют одну функцию
`D119Box____nova_int_method_map____nova_int`.

Контроли с заменой чтения результата на `println(7)` приведены в
[находке 105](296-spec-findings.md#105-несовместимый-явный-тип-метода)
и [находке 106](296-spec-findings.md#106-тип-метода-только-в-результате).
Пробы не устанавливают поведение методов с несколькими ограничениями.

## Волна 57. Видимость полей

[Поправка D222](../../spec/decisions/02-types.md#L14635) снимает модификаторы
полей кортежа. [Правило для методов](../../spec/decisions/02-types.md#L12968)
сохраняется для записей с учётом [D281](../../spec/decisions/02-types.md#L16777).
В исходном примере D222 закрытая для свободной функции область
соответствует современному `priv(type)`.

Oracle 0.1.18 Linux x86_64, исходники `24f0ed6d3bc88a801b9f497b14ef4a74513f265a`,
SHA-256 бинарника `68aecc7653d8e750cf7d442443cb510be286a996f72dfa6ddd12bfaf4d1936e7`.
Под `nova-heavy-slot`, Clang, `NOVA_MULTI_TU=1`, до двух заданий.
`nova test spec_tests/conformance/d222_priv_record_protocol.nv --jobs 2 --full --toolchain clang`
дал PASS. Отдельные программы прошли `nova check`, при успехе —
`nova build --toolchain clang` и запуск.

- `type Point(x int, y int)` и чтение `p.x` после `Point(2, 3)` дали 0/0/0 и 2.
  Добавление перед `x` любого из `priv`, `pub`, `priv(type)` дало
  `E_TUPLE_NO_PRIV` при проверке. Для `type Point priv (x int, y int)`
  результат другой — `E_PRIV_QUALIFIER`.
- Для `type Entry { priv x int }` и `type Entry value { priv x int }`
  метод `@equal(other Entry)` с телом `@x == other.x` и свободная
  функция `same(a Entry, b Entry)` с телом `a.x == b.x` в том же модуле
  дали 0/0/0 и `true` на двух экземплярах со значением 7.
  При замене на `priv(type)` оба метода сохранили результат, обе свободные
  функции отклонены при проверке с `E_PRIV_FIELD_READ` на каждом чтении.
  Контроль свободной функции проверяет доступ, а не соответствие протоколу.

## Волна 58. Функциональные типы

[D20](../../spec/decisions/03-syntax.md#L255), окружение и команды волны 57.
`spec_tests/conformance/d20_unit_type_arrows.nv` прошёл отдельно.
В десяти программах проверены пять пар объявлений. В каждой паре
удалялось только слово `fn` перед `(int) -> int` в типе. С ним все
пять программ прошли проверку и сборку и вывели 7. Без него все пять
отклонены при проверке.

| Позиция | Принятая форма | Где остановился разбор без `fn` |
|---|---|---|
| Псевдоним | `type Callback alias fn(int) -> int` | `->` после типа |
| Параметр | `fn apply(cb fn(int) -> int) -> int` | Ожидалась запятая |
| Поле | `type Holder { cb fn(int) -> int }` | `E_RECORD_FIELD_MISSING_SEPARATOR` |
| Привязка | `ro cb fn(int) -> int = identity` | Ожидался тип |
| Результат | `fn make() -> fn(int) -> int` | Ожидалось тело |

В первой серии только привязка вызывает `cb(7)`. В остальных четырёх
программах `main` печатает константу. Ограничения параметров типа
и сочетания строк эффектов эта серия не проверяет.

Во второй серии `fn identity(n int) -> int => n` вызвана через переменную
типа `Callback`, поле `h.cb(7)`, параметр `apply(identity)` и результат
`ro cb = make()` с последующим `cb(7)`. Все четыре программы прошли
проверку и сборку и вернули 7 на печать.

## Волна 58. Пропуск элементов и полей

[D59](../../spec/decisions/03-syntax.md#L4665) с поправкой
[D486](../../spec/decisions/03-syntax.md#current-d486).
Окружение и команды волны 57. В каждой программе `match` получает
по очереди `[1]`, `[1, 2]`, `[1, 2, 3]`. Запасная ветка возвращает 0.
Все шесть программ прошли проверку и сборку, завершились с кодом 0.

| Образец | Выражение | Вывод |
|---|---|---|
| `[a, z]` | `a * 10 + z` | 0, 12, 0 |
| `[a, .., z]` | `a * 10 + z` | 0, 12, 13 |
| `[.., last]` | `last` | 1, 2, 3 |
| `[_, ..]` | `1` | 1, 1, 1 |
| `[head, ..rest]` | `rest.len()` | 0, 1, 2 |
| `[.., x, ..]` | `x` | 1, 2, 3. [Находка 109](296-spec-findings.md#109-два-пропуска-в-образце-массива) |

[D411](../../spec/decisions/03-syntax.md#L12673). По одному PASS на файл
в `spec_tests/conformance`. Фикстура `d411_record_binding_destructure.nv`
проверяет полный и частичный разбор, переименование, привязку `mut`,
вложенные поля и однократное вычисление источника.
`neg/d411_partial_no_rest_neg.nv` требует `E_RECORD_PATTERN_NEEDS_REST`,
`neg/d411_sum_variant_refutable_neg.nv` — `E_REFUTABLE_BINDING`.
Дополнительная фикстура `d411_array_sized_elem_width.nv` проверяет ширину
элемента фиксированного массива и в покрытие разбора не входит. Разделение памяти
между остатком массива и источником не измерялось.

Контроль `[head, ..rest] => head * 10 + rest.len()` дал 10, 11, 12.
Первое число отличает успешное совпадение с пустым остатком от перехода
к запасной ветке с результатом 0.

## Волна 59. Контекст числового литерала

[D227](../../spec/decisions/03-syntax.md#L11208),
[D489](../../spec/decisions/02-types.md#current-d489) и
[D499](../../spec/decisions/02-types.md#L21334). Oracle 0.1.18 Linux x86_64,
исходники `24f0ed6d3bc88a801b9f497b14ef4a74513f265a`, SHA-256 бинарника
`68aecc7653d8e750cf7d442443cb510be286a996f72dfa6ddd12bfaf4d1936e7`.
Под `nova-heavy-slot`, Clang, Dev, `NOVA_MULTI_TU=1`, до двух заданий.
По одному PASS в `nova test spec_tests/conformance/<путь>.nv --jobs 2 --full --toolchain clang`
для `d227_numeric_literal_inference`, `neg/d227_numeric_literal_range_neg`
и `neg/p1646_literal_arm_inexact_neg`.

Из 19 программ 9 прошли `nova check`, `nova build --toolchain clang`
и запуск. Остальные 10 отклонены на проверке.

| Позиция | Результат |
|---|---|
| Без аннотации | `0xFF` и `3_000_000_000` дали 255 и 3000000000. В C у обеих привязок тип `nova_int` |
| Аннотация и параметр `u8` | В обеих позициях 255 принято, 256 даёт `E_LIT_OUT_OF_RANGE` |
| Аннотация `i8` | −128 принято, −129 даёт `E_LIT_OUT_OF_RANGE` |
| Аннотация `uint` | −1 даёт `E_LIT_OUT_OF_RANGE` |
| Аннотация `f32` | 16777216 принято, 16777217 даёт `E_LIT_INEXACT`, `1e40` даёт `E_LIT_OUT_OF_RANGE` |
| Аннотация `int` и суффикс | `2.0` для `int` даёт `E7301`, отдельный `100u32` без аннотации даёт `E_STMT_SEP_MISSING` |
| Аннотация `*()` | 0 даёт `E7301`, а `0 as *()` сравнивается равным второму такому приведению. [Находка 110](296-spec-findings.md#110-диагностика-целого-литерала-в-позиции-указателя) |
| `mut v = Vec.new()`, затем `v.push(42)` | `E_GENERIC_CTOR_UNTYPED` на конструкторе (№2055). С явным `Vec[int]` и `Vec[u8]` чтение `v[0]` даёт 42 |

## Волна 61. Встроенные операции и протоколы

Волны 61–62. Oracle 0.1.18 Linux x86_64, исходники `24f0ed6d3bc88a801b9f497b14ef4a74513f265a`,
SHA-256 бинарника `68aecc7653d8e750cf7d442443cb510be286a996f72dfa6ddd12bfaf4d1936e7`.
В каталоге сеанса `scratch-opencode/296/check018` сохранены `run61target`,
`run62target`, файлы `.ck`, `.bd`, `.out` и `.err`. Адресно, в слоте на двух
ядрах, `NOVA_MULTI_TU=1`, Dev, если не оговорено иное. Для каждой фикстуры
`nova test FILE --jobs 2 --full --toolchain clang`. Для отдельных программ
`nova check FILE`, после успеха `nova build --toolchain clang FILE -o BIN`,
затем запуск собранной программы.

- D109. Фикстура `d109_primitive_builtin_methods` прошла. Для `int` в
  z61eq проверки `eq`, `lt` и повторного хеширования дали три `true`.
  z61compare дал `true` для `5.compare(7) < 0` через привязку. Контроль
  z61boolean с `bool.lt` отклонён при проверке с `E_UNKNOWN_METHOD`.
  У z61zero равенство кортежей с нулями разных знаков дало `true`,
  после замены второго элемента — `false`. У z61nan кортеж с NaN
  не равен себе. В z61hash хеши нулей разных знаков различаются,
  как оговорено в D109. Не все типы полей и формы синтеза проверены.
- D237. Прошли `d237_protocol_method_naming` и `d237_value_record_user_equal`.
  Ограничение `[T Hash]` в z61bound дало `true`. Старое имя в z61old
  и вызов `equal` на целом в z61equal описаны в находках 114 и 115.
  Сигнатуры форматирования сверены по прелюдии, без нового запуска.
- Уточнение D254 к исходной таблице D109. z61string и z61stringlt дали
  при проверке `E7320` и `E_UNKNOWN_METHOD`, а z61stringequal вывел `true`.

## Волна 62. Поля и индексы

[Условия проверки](#волна-61-встроенные-операции-и-протоколы).
- D221. Прошла `d221_pattern_destructure_spread`. Вне методов типа
  `Entry` привязка открытого поля с `..` (z62rest) вывела 4.
  Именование поля `priv(type)` напрямую и внутри записи (z62named,
  z62nested) дало `E_PRIV_FIELD_PATTERN`. Раскрытие в свободной
  функции (z62spread) дало `E_PRIV_FIELD_INIT_SPREAD`. В статической
  функции типа (y62inside) замена открытого поля при раскрытии вывела 9.
  Предварительный z62inside не содержал точки перед именем функции.
  Закрытое поле в каждой разновидности цикла отдельно не проверялось.
- D226. Прошла `d226_signed_len_arith`. z62count с `int` для `len()`
  и `cap()` напечатал `2 true 7`, включая чтение по индексу `n - 1`.
  z62positive после `reserve(3)` через аргумент `int` вывел длину 2.
  Присваивание длины в `u64` и передача `u64` в `reserve` (z62size,
  z62capacity) дали `E_IMPLICIT_NARROWING` при проверке.

## Волна 62. Сериализация и рефлексия

[Условия проверки](#волна-61-встроенные-операции-и-протоколы).
- D340, D341, D342, D344, D345, D346. Для пяти файлов из
  `std/src/encoding/serde` (`record_autoderive_test`, `field_attrs_test`,
  `sum_autoderive_test`, `tagging_test`, `decode_errors_test`) первая
  попытка с библиотекой дистрибутива дала `CODEGEN-FAIL` до запуска,
  `E_METHOD_REDEFINITION` на `JsonValue.serialize` в `json.nv:204`.
  В каталоге исходников выпуска с `NOVA_STD_PATH="$PWD/std"` те же
  пять отдельных команд дали по одному PASS (`62local-*.log`).
  Содержимое обоих `json.nv` совпадает. Это зависимость результата
  от пути к библиотеке. Первопричина не установлена.
  Целое 2⁵³+1 читается точно, для дробного значения и вещественного
  числа за пределами точности проверяется `LossyInteger`.
  Полный перебор кодеков, предел глубины и сортировка ключей не измерялись.
- D438. По одному PASS у `reflect_record_rename_pos`,
  `reflect_recursive_ref_pos`, `reflect_sum_reprs_pos` и
  `neg/reflect_missing_impl_neg`. Проверены имена и пропуск полей,
  циклическая ссылка, варианты представления и отказ при недоступности
  протокола у типа поля. Интерпретация схемы потребителем вне проверки.

## Волна 62. Документация, линтер и измерения

- D96, D105, D106. Формы атрибутов и модификаторы примеров сверены
  по журналу. Генератор документации и извлечение примеров в этой
  серии не запускались.
- D428. `nova lint lint.nv` для `// nova:allow W_UNUSED_IMPORT` дало
  одно замечание `E_LINT_ALLOW_NO_REASON`. После добавления
  `-- intentional` в reason.nv замечаний нет. Оба кода выхода 0.
  В этих файлах нет фактического неиспользуемого импорта, проверена
  обязательность причины. `nova:expect` отдельно не проверялся.
- D121. z62bench с одним `measure` прошёл проверку, сборку и запуск.
  Вывод 7 из main. Отрицательные фикстуры `n1_bench_no_measure` и
  `n2_bench_two_measure` прошли с ожидаемыми отказами. Время и число
  повторов через `nova bench` не измерялись.
