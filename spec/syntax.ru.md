# Синтаксис

> Русская и английская редакции имеют равную силу.

## Минимальные примеры

В исполняемой программе `main` служит точкой входа. Эффект `Io` в её сигнатуре разрешает вывод.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_hello_example.nv -->

```nova
module standalone.spec_hello_example

fn double(x int) -> int => x * 2

fn main() Io -> () {
    println("hello")
    println(double(21))
}
```

Программа печатает `hello`, затем `42`. Вызов `double(21)`
передаёт целое число `21` параметру `x` и возвращает произведение.

## Разделители

| Конструкция | На разных строках | На одной строке |
|---|---|---|
| Операторы | Перенос строки | `;` |
| Ветки `match` | Перенос строки | `,` |
| Поля литерала записи, аргументы, элементы импорта и массива | `,` | `,` |

Правило разделителей задаёт [D452](decisions/03-syntax.md#current-d452).
В списках аргументов, полей литерала и элементов допустима хвостовая запятая.
В многострочном `match` ветки разделяются переносом строки.

Когда выражение продолжается, перенос строки входит в выражение.
Оставляйте бинарный оператор в конце строки. Цепочка вызовов может
продолжаться с `.method()` на следующей строке.
[D49](decisions/03-syntax.md#current-d49)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_separator_example.nv -->

```nova
module standalone.spec_separator_example

fn main() Io -> () {
    ro a = 1; ro b = 2
    ro sum = a +
        b
    ro description = match sum {
        3 => "three"
        _ => "other"
    }
    ro marker = match sum { 3 => "yes", _ => "no" }
    println("${description} ${marker}")
}
```

## Числовые литералы

Целые записываются в десятичной системе или с префиксом
`0x`, `0b`, `0o`. Символ `_` разделяет соседние цифры
по [D44](decisions/03-syntax.md#current-d44).

По [D489](decisions/02-types.md#current-d489) целый литерал принимает
ожидаемый целый тип, если входит в диапазон, или вещественный тип,
если значение представимо точно. Литерал с точкой или экспонентой
принимает вещественный тип. Он округляется до ближайшего представимого
значения, как `0.1` в `f32`. Без ожидаемого типа используются
`int` для целого литерала и `f64` для дробного. Для явного
преобразования используйте `as`. Символьный литерал имеет тип `char`.
К числовому значению с уже известным типом применяется
[D491](decisions/02-types.md#current-d491).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_numeric_literal_example.nv -->

```nova
module standalone.spec_numeric_literal_example

fn main() Io -> () {
    ro byte_value u8 = 0xC8
    ro rounded f32 = 0.1
    ro exact f32 = 16_777_216
    ro x f64 = 3.0
    println(byte_value)
    println(rounded > 0.0)
    println(exact as int)
    println(x.hypot(4.0))
}
```

## Аннотации типа

Записывайте тип после имени через пробел, как в `value int`.
Это правило действует для параметров, полей и привязок. В литерале
записи двоеточие отделяет имя поля от значения, как в `id: 1`.
[D184](decisions/03-syntax.md#current-d184)

## Повторное связывание имени

Объявление `ro`, `mut` или `consume` с уже занятым именем
создаёт новую привязку. Правая часть читает прежнюю привязку.
Новый тип и режим могут отличаться. Присваивание `x = value`
обновляет существующую изменяемую привязку.

Если прежняя привязка всё ещё владеет ресурсом `consume`, её
перекрытие в той же области вызывает `E_REBIND_LIVE_CONSUME`.
Правая часть может потребить прежнее значение перед появлением
новой привязки. [D347](decisions/03-syntax.md#current-d347)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_rebinding_example.nv -->

```nova
module standalone.spec_rebinding_example

fn main() Io -> () {
    ro value = 7
    ro value = value + 1
    ro value = "count=${value}"
    println(value)
}
```

## Тело функции и результат

По [D40](decisions/03-syntax.md#current-d40) после `=>` записывается одно
выражение, а тело из нескольких шагов заключается в `{ … }`.
Выражение после `=>` или последнее выражение блока даёт результат.

По [D45](decisions/03-syntax.md#current-d45) тип результата тела после `=>`
может выводиться из выражения. Для тела-блока укажите `-> T`, если
результат имеет тип, отличный от `()`. У публичных функций
явно указывайте тип результата по соглашениям оформления.

Если тело после `=>` строит запись, имя её типа укажите один раз.
С явным результатом `-> Point` используйте `=> { x, y }`.
Если тип результата выводится, используйте `=> Point { x, y }`.

## Именованные аргументы и значения по умолчанию

Укажите параметры со значением по умолчанию после обязательных.
Передавайте обязательный аргумент по позиции. Чтобы заменить значение
по умолчанию, передайте аргумент по имени. Именованные аргументы идут
после позиционных. Если аргумент пропущен, значение по умолчанию
вычисляется при каждом вызове. Выражение может обращаться к предыдущему
параметру или константе модуля. Формы передачи последнего
функционального аргумента описаны в
[D102](decisions/03-syntax.md#current-d102).

Пример печатает `12`, затем `18`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_default_argument_example.nv -->

```nova
module standalone.spec_default_argument_example

fn scale(value int, by int = 2) -> int => value * by

fn main() Io -> () {
    println(scale(6))
    println(scale(6, by: 3))
}
```

[Исполняемый пример](../spec_tests/conformance/standalone/spec_default_argument_example.nv).

## Видимость и объявления модуля

Объявления `export`, область `priv` и инициализация
модульных значений описаны в главе [«Модули»](modules.ru.md).
[D184](decisions/03-syntax.md#current-d184)

Методы чтения и записи свойства могут иметь одно имя.
Метод чтения `@name()` принимает ноль аргументов. Метод записи
`mut @name(v str) -> @` принимает один аргумент и возвращает
изменяемый получатель по D409. Для вызова метода указывайте скобки
по D117. Перегрузки, различающиеся режимами параметров, выбираются
по D84: `consume`, затем `mut`, затем `ro`. Для выбора кандидат
должен быть как минимум столь же специфичным по каждой позиции
и более специфичным хотя бы по одной. При перекрёстном преимуществе
возникает неоднозначность. Допустимость аргумента определяется
правилами режима, в том числе D326.

## Объявление типов

| Форма | Тип |
|---|---|
| `type User { id int }` | Запись |
| `type Point(int, int)` | Кортеж с позиционными полями |
| `type Point(x int, y int)` | Кортеж с именованными полями |
| `type Price int` | Отдельный тип с представлением базового типа |
| `type Count alias int` | Псевдоним типа |
| `type Marker` | Тип без полей |
| `type Choice enum First(int) \| Second(str)` | Именованный суммарный тип |
| `type Numeric set int \| f64` | Множество типов для ограничений |

[D17](decisions/02-types.md#current-d17) · [D52](decisions/02-types.md#current-d52) ·
[D215](decisions/02-types.md#current-d215) ·
[D310](decisions/02-types.md#current-d310) · [D406](decisions/02-types.md#current-d406).

В объявлении `enum` каждый вариант может быть без полей,
с позиционными полями в скобках или с именованными полями
в фигурных скобках. В одну строку варианты разделяются `|`.
При многострочной записи поставьте `|` перед каждым вариантом.
Числовые значения вариантов описаны в главе
[«Преобразования типов»](conversions.ru.md).

### Временное `consume`-значение в позиции заимствования

По [D476](decisions/03-syntax.md#current-d476) временное значение
`consume`-типа в заимствующем аргументе или получателе метода
образует область очистки по [D188](decisions/03-syntax.md#current-d188).
Область заканчивается после выражения, которому нужен ресурс.
Например, в `f(make_ticket().number(), g())` очистка временного
ресурса завершается до вызова `g()`. Если один вызов заимствует
несколько временных ресурсов, они очищаются после вызова в обратном
порядке. Передача в параметр `consume` передаёт владение напрямую (D133).

Условие цикла создаёт такую область на каждой итерации. Правый
операнд `&&` создаёт её, только когда вычисляется. Сигнатура
окружающей функции учитывает эффекты очистки. У строго линейного типа
остаётся обязанность потребить ресурс (D432).

На Oracle 0.1.11 выражение `make_ticket().number()` для проверенного
ресурса выполнилось без вызова `@cleanup`. Это класс №1107.
Блок `consume ticket { … }` с готовой привязкой возвращает значение,
а выражение `consume ticket = make_ticket() { … }` Oracle отклоняет.
[Статус реализации](decisions/README.md#consolidation-pilot).

### Рекурсивные типы и `indirect`

[D477](decisions/02-types.md#current-d477) задаёт представление сумм и
явную косвенность. Если рекурсивная нагрузка дала бы бесконечный
размер, разорвите цикл маркером `indirect`. Место размещения
значения определяет анализ убегания по [D488](decisions/02-types.md#current-d488).

- В суммарном типе маркер ставится перед именем варианта, например
  `indirect Node(Tree, Tree)`. Нагрузка варианта целиком хранится
  косвенно. Шаблон варианта связывает её значения напрямую.
- В `value`-записи маркер ставится после имени поля, например
  `child indirect Option[Job]`.
- Маркер допускается и без рекурсии. Для нагрузки, которая уже
  представлена ссылкой на кучевой объект, дополнительной косвенности нет.

Для построения рекурсивного значения нужен базовый случай, например
`Leaf(int)` или `None`. D477 различает бесконечный размер без
косвенности (`E_RECURSIVE_NEEDS_INDIRECT`) и отсутствие базового
случая (`E_RECURSIVE_NO_BASE_CASE`). Обычная кучевая запись хранится
по ссылке и может ссылаться на себя без этого маркера.

Oracle 0.1.11 читает маркер на варианте и продолжает размещать
сумму в куче. [Исполняемый пример](../spec_tests/conformance/standalone/d477_5b_indirect_parse_only_oracle_pos.nv)
проверяет построение дерева и сопоставление его вариантов.
Проверенная Карина отклоняет маркер. Реализация представления и
диагностик описана в [плане 274.15](../docs/plans/274.15-infinite-type-detector.md).

## Создание значений

Для записи укажите поля в фигурных скобках. Поле записи или
кортежа с именованными полями доступно по имени. К элементу
позиционного кортежа обращаются по индексу с нуля, например
`pair.0`. Oracle 0.1.11 отклоняет при сборке проверенный
конструктор кортежа с позиционными полями. В примере ниже
используется кортеж с именованными полями.
[D37](decisions/03-syntax.md#current-d37) ·
[Статус реализации](decisions/README.md#consolidation-pilot).

Для конструктора варианта можно явно указать сумму, например
`Shape.Circle`. Если имя варианта неоднозначно, его разрешают
по объявленному ожидаемому типу. При отсутствии такого типа
укажите имя суммы. Вариант без полей записывается без скобок.
[D54](decisions/03-syntax.md#current-d54) · [D478](decisions/02-types.md#current-d478)

Пустому массиву можно задать тип аннотацией `[]T`. Для создания
с резервом используйте `[]T.new(cap: …)`. В `HashMap[str, int].new()`
скобки задают параметры типа. В `rows[i].len()` они индексируют
значение. [D38](decisions/03-syntax.md#current-d38) ·
[D372](decisions/02-types.md#current-d372).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_value_construction_example.nv -->

```nova
module standalone.spec_value_construction_example

type Price int
type Count alias int
type Marker
type Point(x int, y int)
type Item { label str, count Count }

type Shape enum
    | Origin
    | Offset(int, int)
    | Circle { radius int }

fn main() Io -> () {
    ro point = Point(2, 3)
    ro item = Item { label: "boxes", count: point.x + point.y }
    ro shape = Shape.Circle { radius: 4 }
    ro size = match shape {
        Origin => 0
        Offset(x, y) => x + y
        Circle { radius } => radius
    }
    ro empty []int = []
    mut items = []int.new(cap: 2)
    items.push(size)
    println("${item.label}: ${item.count}")
    println(size)
    println(empty.len())
    println(items[0])
}
```

## Литералы коллекций

В позиции с ожидаемым типом `#from_pairs` литерал `[key: value]`
строит значение этого типа. Атрибут `#from_fields` задаёт аналогичное
преобразование литерала `{field: value}`.

Компилятор передаёт число элементов в конструктор `Type.new(cap: …)`.
Затем он заполняет коллекцию через `insert`. Если определён
`insert_new`, компилятор может вызвать его вместо `insert`.
Отсутствие конструктора у помеченного типа вызывает ошибку.
[D108](decisions/03-syntax.md#current-d108) ·
[D450](decisions/02-types.md#current-d450).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_collection_literal_example.nv -->

```nova
module standalone.spec_collection_literal_example

#from_pairs
type Counted[K, V] {
    count int
    requested int
}

export fn Counted[K, V].new(cap int = 0) -> Self =>
    { count: 0, requested: cap }

fn Counted[K, V] mut @insert(_key K, _value V) -> () {
    @count += 1
}

fn main() Io -> () {
    ro counted Counted[int, str] = [1: "a", 2: "b"]
    println(counted.requested)
    println(counted.count)
}
```

## Сопоставление с образцом

`match` проверяет ветки сверху вниз. Ветка имеет форму
`pattern => result`. Дополнительное условие `if condition`
вычисляется после совпадения образца. Результат первой подходящей
ветки становится результатом всего `match`. Типы результатов
должны быть совместимы.
[D19](decisions/03-syntax.md#current-d19)

| Форма | Пример |
|---|---|
| Литерал | `0`, `"hello"`, `'a'`, `true` |
| Имя или пропуск | `value`, `_` |
| Вариант суммы | `Some(value)`, `None` |
| Запись и кортеж | `Entry { key, .. }`, `(x, y)` |
| Массив | `[head, .., last]` |
| Альтернативы | `Red \| Yellow` |

По [D486](decisions/03-syntax.md#current-d486) образец варианта относится
к типу проверяемого значения. Квалифицированное имя варианта
`Type.Variant` явно указывает сумму. Литерал проверяется в ожидаемом типе проверяемого
значения, включая различие целых и символов (D128). Чтобы сравнить
со значением именованной константы, используйте условие ветки,
например `n if n == LIMIT`.

Альтернативы `|` связывают одинаковые имена с одинаковыми типами.
Каждое имя получает значение из совпавшей альтернативы по имени.
В Oracle 0.1.11 объединение веток `First(n, label)` и
`Second(label, n)` из примера воспроизводит сбой №1510.
[Реестр 221.1](../docs/plans/221.1-bug-sweep.md).

| Позиция | Ограничения |
|---|---|
| Привязка или заголовок `for` | Образец должен совпадать с любым входным значением данного типа. |
| Ветка `match` | Допускаются все формы из таблицы. |
| Условие `if` или `while` | Одиночное имя требует `ro` или `mut`. Литералы, альтернативы и одиночный `_` отклоняются. |

Ограничения позиции действуют на любой глубине. В условии режим
перед одиночным именем записывается как `if ro name = expr`.
Для поля внутри образца укажите режим у имени, как в
`Some(mut value)` или `Some(consume value)`. Аннотация имени
проверяет тип. Для пропуска части полей или элементов укажите `..`.
[D34](decisions/03-syntax.md#current-d34) · [D486](decisions/03-syntax.md#current-d486)

Ветка с `_` покрывает остальные значения. Для исчерпывающего
`match` нужно покрыть все варианты суммы или оба значения
`bool`. Для открытых типов обычно нужна ветка по умолчанию.
При неполном покрытии компилятор выдаёт `E_MATCH_NON_EXHAUSTIVE`.
Пропуск `_` не может потерять линейное значение. Владеющее имя
можно связать с `consume`, а при однозначной передаче хвостом или
конструктором действует D157.
[D461](decisions/03-syntax.md#current-d461). Ограничения имён — D487.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_matching_example.nv -->

```nova
module standalone.spec_matching_example

type Payload enum First(int, str) | Second(str, int) | Empty

fn describe(value Payload) -> str => match value {
    First(n, label) if n > 0 => "${label}=${n}"
    Second(label, n) if n > 0 => "${label}=${n}"
    _ => "no positive value"
}

fn main() Io -> () {
    println(describe(Payload.First(7, "first")))
    println(describe(Payload.Second("second", 9)))
    println(describe(Payload.Second("zero", 0)))
}
```

### Литералы и шаблоны записей

Если имя поля совпадает с именем переменной, укажите его один раз.
Сокращённую запись можно сочетать с явными полями, как
в `Entry { key, value, source: "example" }` (D52).

В шаблоне `key: name` связывает поле `key` с именем `name`.
Если часть полей пропущена, добавьте `..` по D486 §3. Условие после
`if` проверяется после совпадения шаблона.
[D17](decisions/02-types.md#current-d17) · [D486](decisions/03-syntax.md#current-d486).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_record_pattern_example.nv -->

```nova
module standalone.spec_record_pattern_example

type Entry { key str, value int, source str }

fn describe(entry Entry) -> str => match entry {
    Entry { key: name, value, .. } if value > 0 => "${name}: ${value}"
    _ => "no positive value"
}

fn main() Io -> () {
    ro key = "alice"
    ro value = 42
    println(describe(Entry { key, value, source: "example" }))
}
```

### Циклы `for`, `while` и `loop`

В `for pattern in expr` выражение после `in` вычисляется один раз
до начала итераций (D58). Шаблон должен совпадать с каждым элементом.
Разрешены кортежи и записи. Для частичной деструктуризации записи
укажите `..`. Каждый проход создаёт новую привязку. По умолчанию она
неизменяема, а `mut` разрешает присваивание (D32, D33).

Аннотация типа имени в шаблоне проверяет тип элемента (D486).
Проверенный Oracle принимает `for n int in …`, но отклоняет
`for (a int, b) in …`. [Статус реализации](decisions/README.md#consolidation-pilot).

`break` завершает цикл, `continue` начинает следующую итерацию.
Обе формы имеют тип `never` (D25). По [D485](decisions/03-syntax.md#current-d485)
значение допускается у `break` внутри `loop`, и оно становится
результатом цикла. Проверенные Oracle и Карина ещё отклоняют эту форму.
[Статус реализации](decisions/README.md#consolidation-pilot).

### Сопоставление в условии

`if pattern = expr` и `while pattern = expr` выполняют тело при
совпадении образца. Имена из образца доступны в теле и в дополнительном
булевом условии после `&&`. Для одиночного имени укажите `ro` или `mut`.
[D34](decisions/03-syntax.md#current-d34) · [D486](decisions/03-syntax.md#current-d486).

`while` вычисляет условие перед каждой итерацией. При несовпадении
образца или ложном дополнительном условии цикл завершается. На каждой
итерации образец связывает новые значения. Тип цикла — `()`.
Проверенная Карина пока отклоняет обращение к имени из образца в условии
после `&&`. [Статус реализации](decisions/README.md#consolidation-pilot).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_control_flow_example.nv -->

```nova
module standalone.spec_control_flow_example

fn next(n int) -> Option[int] {
    if n < 3 { return Some(n) }
    None
}

fn main() Io -> () {
    ro pairs = [(1, 2), (3, 4)]
    for (a, b) in pairs {
        println(a + b)
    }

    mut n = 0
    while Some(value) = next(n) && value < 2 {
        n += 1
        println(value)
    }

}
```

## Замыкания

Краткая форма `|x| expr` получает типы из контекста или первого вызова.
Например, первый вызов `inc(41)` в примере задаёт тип параметра `int`.
В полной форме `fn(x int) Io -> () => expr` сигнатура задаётся явно.
Обе формы допускают тело-блок.

По [D22](decisions/03-syntax.md#current-d22)
эффекты краткого замыкания выводятся из его тела. Они должны
укладываться в контекстную сигнатуру и быть доступны в точке создания.
Доступность определяется эффектами окружающей функции и активными
обработчиками `with`.

Полное замыкание объявляет собственную строку эффектов по
[D62](decisions/04-effects.md#current-d62). Пропущенная позиция эффектов
задаёт пустую строку. Прямой необъявленный эффект вызывает ошибку.
Транзитивный необъявленный эффект вызывает ошибку с `--strict-effects`.
В типе функционального значения строка задаёт минимальный набор по
[D448](decisions/04-effects.md#current-d448).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_closure_example.nv -->

```nova
module standalone.spec_closure_example

fn main() Io -> () {
    ro inc = |x| x + 1
    ro print_value = fn(x int) Io -> () => println(x)
    print_value(inc(41))
}
```

## Функциональный аргумент после скобок

Если последний параметр функции имеет функциональный тип, его можно
передать после скобок вызова по [D43](decisions/03-syntax.md#current-d43).
Форма `run() { … }` передаёт блок без параметров.
Форма `apply(20) fn(x int) -> int { … }` передаёт функцию с параметром
по правилам D22. Скобки вызова обязательны. Блок или `fn` начинается
на той же строке, что и закрывающая скобка вызова. Краткое замыкание
`|x| expr` передаётся внутри скобок.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_function_body_example.nv -->

```nova
module standalone.spec_function_body_example

fn double(x int) => x * 2

fn run(body fn() -> int) -> int => body()

fn apply(x int, body fn(int) -> int) -> int {
    ro result = body(x)
    result
}

fn show(value int) Io {
    println(value)
}

fn main() Io -> () {
    ro first = run() { double(21) }
    ro second = apply(20) fn(x int) -> int {
        ro increment = 2
        x + increment
    }
    show(first)
    show(second)
}
```

## Методы и статические функции

Статическая функция объявляется как `fn Account.new(…) -> Account`.
Метод объявляется как `fn Account @balance() -> int`.
В теле метода `@` обозначает получателя, а `@total` — его поле.
Чтобы изменять получателя, объявите метод с `mut @` и вызовите
его на изменяемом значении.

Запись `account.balance()` вызывает метод, а `Account.new(100)`
вызывает статическую функцию. Чтобы передать вызов как значение
с уже выбранным получателем, используйте замыкание `|| account.balance()`.
Значение статической функции записывается как `Account.new`.
[D35](decisions/03-syntax.md#current-d35).

### Порядок вычисления аргументов

Компилятор вычисляет получатель метода перед аргументами, а аргументы —
слева направо, в порядке записи. Порядок наблюдаем, если выражения
производят эффекты. Правило зафиксировано в [D484](decisions/03-syntax.md#current-d484)
и уточняет D188.

Операнды вычисляются слева направо по тому же правилу (D46, D484 §6).
Для `&&`, `||` и `??` правый операнд вычисляется только при
необходимости. Для составного присваивания сначала вычисляется левая сторона.

[Проверки порядка вычисления](../spec_tests/conformance/standalone/p1627_eval_order_hoisted_forms.nv).
Границы реализации отслеживаются в [реестре 221.1, №685](../docs/plans/221.1-bug-sweep.md).

### Значения методов

Запись `Type.@method` обозначает значение метода.
D458 обозначает получателя первым параметром типа, например
`fn(mut @Purse, int) -> @`, и задаёт вызов через `x.(f)(5)`.
Запись `@` в возвращаемом типе обозначает тип получателя.
Синтаксис D458 для вызова и аннотации отложен до v0.2 по
[плану 273](../docs/plans/273-one-form-for-methods-and-functions.md).
Oracle 0.1.11 отклоняет вызов через точку со скобками.
[D458](decisions/02-types.md#current-d458).

### Параметры типов у методов

Именованный обобщённый тип может объявлять параметр в скобках
ресивера, как в `fn Option[T] @map[U]`. Для ресивера вида `[]T`
объявите `T` в префиксе `fn[T]`. Каждый параметр объявляйте один
раз. Собственные параметры типа метода указывайте после его имени,
как в `fn[T] []T @map[U](f fn(T) -> U) -> []U`.
[D35](decisions/03-syntax.md#current-d35) · [D145](decisions/02-types.md#current-d145)

## Делегирование через `use name Type`

В объявлении записи `use account Account` создаёт поле с явным
именем `account`. По [D39](decisions/02-types.md#current-d39)
внешняя запись предоставляет доступ к полям и методам вложенного
значения. Если внешняя запись объявляет одноимённый метод, вызов
выбирает её метод. Чтобы обратиться к вложенному значению, укажите
поле `account` в пути. Вложение сохраняет отдельные типы записей.
При выборе имени поля применяйте [D30](decisions/03-syntax.md#current-d30).

Рабочий пример использует явный путь для `with_bonus()` и `total`.
Oracle 0.1.11 принимает прямой доступ через внешнюю запись при
проверке типов, но выдаёт некорректный C для этих двух форм.
[Статус реализации](decisions/README.md#consolidation-pilot).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_delegation_example.nv -->

```nova
module standalone.spec_delegation_example

type Account { total int }

fn Account.new(total int) -> Account => { total }
fn Account @balance() -> int => @total
fn Account @with_bonus(bonus int) -> int => @total + bonus

type AuditedAccount {
    use account Account
    fees int
}

fn AuditedAccount @balance() -> int => @account.balance() - @fees

fn main() Io -> () {
    ro account = Account.new(100)
    ro audited = AuditedAccount { account, fees: 3 }
    ro bonus = audited.account.with_bonus(5)
    println(bonus)
    println(audited.balance())
    println(audited.account.total)
}
```

## Передача параметров

Параметр без модификатора доступен только для чтения. Параметр
`mut` позволяет изменить значение у вызывающего. Параметр `consume`
принимает владение. [Режимы и размещение](runtime.ru.md).

### Доступ через указатель

D483 задаёт запись `p*.field` и `p*.method()` для членов указуемого
значения. Укажите по одной звезде на каждый уровень указателя.
Перед точкой пробел не ставится. Используйте `p.read()` для операции
над самим указателем. Для записи через указатель или вызова
изменяющего метода цели нужен указатель с правом записи.
Oracle 0.1.11 и проверенная сборка Карины отклоняют явную
постфиксную форму.
[D483](decisions/02-types.md#current-d483) · [D216](decisions/02-types.md#current-d216).

По D216 типизированный указатель не допускает null. Представляйте
указатель из C, который может быть null, как `Option[*T]`. Применяйте
`unsafe` для адресной арифметики и операций с `*uninit T`. Обычные
`p.read()` и `p.write(v)` на инициализированных типизированных
указателях подчиняются режиму доступа указателя.

### Типы ссылок

Используйте `ref T` для чтения и `ref mut T` для записи через ссылку.
Ссылка закреплена за одним местом. Из функции можно вернуть ссылку
на место, которое переживёт вызов. Это правило действует и для
обобщённой функции. Если связать результат вызова с обычным локальным
именем, связывание читает значение. Тип ссылки запрещён у именованных
локальных переменных, полей и аргументов типов.
[D480](decisions/02-types.md#current-d480) ·
[D326](decisions/02-types.md#current-d326).

Oracle 0.1.11 исполняет пример и печатает `7`. Проверенная сборка
Карины отклоняет тип результата.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_reference_return_example.nv -->

```nova
module standalone.spec_reference_return_example

fn read_ref[T](mut value T) -> ref T => value

fn main() Io -> () {
    mut n = 7
    ro value = read_ref(n)
    println(value)
}
```

[Исполняемый пример](../spec_tests/conformance/standalone/spec_reference_return_example.nv).

**Линейность через указатель** ([D216](decisions/02-types.md#current-d216)):
`p.write(v)` / `p.write_at(i, v)` и `p.read()` / `p.read_at(i)` — копия, только обычный `T`;
`p.write_consume(v)` / `p.write_consume_at(i, v)` — владение в память, для любого `T`;
`p.read_consume()` / `p.read_consume_at(i)` — изъятие, результат владеющий; посмотреть, не
изымая, — `p.view(f)` / `p.view_at(i, f)`: элемент одалживается замыканию видом-параметром.

**Изменение через параметр `mut`.** Если значение размещается
на стеке, присваивание параметру меняет значение в хранилище
вызывающего кода. Если значение размещается в куче, изменение
объекта видно вызывающему коду. Присваивание параметру в этом
случае меняет только локальную привязку. Компилятор предупреждает
об этом с помощью `W_MUT_HEAP_PARAM_REBIND`.

Временное значение с кучевым представлением можно передать как
аргумент `mut`. К таким значениям относятся записи без `value`,
newtype над кучевым типом и функции. Примитивы, записи `value`,
суммы и кортежи имеют стековое представление.
[D326](decisions/02-types.md#current-d326)

### Изменяемость полей

Поле `ro` сохраняет доступ только для чтения и при изменяемом
получателе. Для изменения остальных полей требуется изменяемая
привязка или получатель. [Действующие правила](runtime.ru.md).

## Перегрузка операторов

Стандартные операторы автоматически вызывают методы с фиксированными
именами:

<!-- nova-example: ../spec_tests/conformance/standalone/spec_operator_example.nv -->

```nova
module standalone.spec_operator_example

type Distance { units int }

fn Distance @plus(other Distance) -> Distance =>
    { units: @units + other.units }

fn Distance @compare(other Distance) -> int =>
    @units - other.units

fn main() Io -> () {
    ro left = Distance { units: 7 }
    ro right = Distance { units: 5 }
    ro total = left + right
    println(total.units)
    println(left > right)
}
```

| Оператор | Метод | | Оператор | Метод |
|---|---|---|---|---|
| `+` | `@plus(o)` | | `==` | `@equal(o) -> bool` |
| `-` (binary) | `@minus(o)` | | `<` | `@compare(o) -> int` |
| `-` (unary) | `@neg()` | | `<=` | `@compare(o) -> int` |
| `*` | `@times(o)` | | `>` | `@compare(o) -> int` |
| `/` | `@div(o)` | | `>=` | `@compare(o) -> int` |
| `%` | `@rem(o)` | | `!` | НЕ перегружается (строго `bool`) |
| `\|` | `@bitor(o)` | | `<<` | `@shl(n)` |
| `&` | `@bitand(o)` | | `>>` | `@shr(n)` |
| `^` | `@bitxor(o)` | | `~` | `@bitnot()` |
| `a[i]` | `@index(i)` | | `a[i]=v` | `mut @index(i, v)` |
| `a[x..y]` | `@index(r Range)` + `@end_index()` | | | |

Для `==` и `!=` применяется `Equal`. Если `Equal` использует
реализацию по умолчанию, равенство определяется условием
`@compare(other) == 0`. Упорядочивающие сравнения читают знак
результата `@compare`. Для кучевой записи без `Equal` равенство
проверяет идентичность. Для суммы или `value`-записи без `Equal`
требуется подходящий метод равенства.
[D183](decisions/02-types.md#current-d183) ·
[D363](decisions/03-syntax.md#current-d363)

`a[i]` использует `Index`, присваивание `a[i] = v` использует
`MutIndex` (D240). Составное присваивание использует метод
соответствующего оператора. Логические `!`, `&&`, `||`
принимают `bool`. Перегрузка этих трёх операторов отсутствует.
[D46](decisions/03-syntax.md#current-d46)

### Индексация срезом

Если вы записали срез как `x[a..b]`, `x[a..]`, `x[..b]` или
`x[a..=b]`, тип должен удовлетворять `RangeIndex[V]`. Для этого
нужны `@index(r Range) -> V` и `@end_index() -> int`. Открытую
верхнюю границу задаёт `end_index()`. Чтобы получить число элементов
непрерывного буфера для копирования, используйте `Contiguous[T].len()`.

Если вы передаёте готовое значение `Range` в форме `x[r]`, достаточно
обычного `Index[Range, V]`. Операция использует `@index`. У готового
диапазона обе границы уже заданы.
[D238](decisions/03-syntax.md#current-d238) · [D470](decisions/03-syntax.md#current-d470) ·
[D299](decisions/02-types.md#current-d299).
[Исполняемые примеры срезов](../spec_tests/conformance/standalone/d470_slice_forms.nv).

## Числовые методы стандартной библиотеки

Числовые функции с получателем вызываются как методы.
Например, `x.hypot(y)` вычисляет длину гипотенузы, а `y.atan2(x)` —
угол от положительного направления оси X. Сигнатуры методов приведены
в [модуле math](../std/src/runtime/math.nv). Для разбора вещественного
числа из строки используйте `s.to_f64()`.
[Правила преобразований](conversions.ru.md).

## Протоколы

Протокол задаёт контракт методов. Объявите его как
`type Name protocol { … }`. Тип удовлетворяет контракту структурно.
Параметр протокольного типа, например `x Measured`, позволяет передать
разные конкретные типы и выбирает реализацию метода при выполнении.
В объявлениях методов протокола `Self` обозначает тип получателя (D66).
[D53](decisions/02-types.md#current-d53) ·
[D42](decisions/02-types.md#current-d42) · [D9](decisions/01-philosophy.md#current-d9) ·
[D15](decisions/02-types.md#current-d15).

Обычный параметр функции использует имя объявленного протокола.
Анонимный контракт можно указать в ограничении параметра типа по D72.

В обычном протокольном параметре и в ограничении типа проверяется
полная сигнатура метода после подстановки типов. Режимы получателя
и параметров (`ro`, `mut`, `consume`) должны совпадать. Тип результата
сравнивается с квалификатором, например `-> ro T` (D176).

D497 уточняет отдельный случай подстановки функции с параметром
протокольного типа в слот функционального типа. Протокол слота
должен предоставлять все методы, требуемые принимающей функцией.
Сигнатуры сопоставляются по [D497](decisions/02-types.md#current-d497).

## Параметры типов и ограничения

Параметры типов указываются в квадратных скобках, например
`fn identity[T](x T)` (D16). Запись `[T Measured]` требует, чтобы
конкретный тип удовлетворял протоколу. Компилятор подставляет
конкретный тип для каждого использования обобщённой функции (D72).
Имена, используемые в ограничении, объявляются до него.
Массивы `[]T` и `[N]T` описаны в D27.
[D16](decisions/03-syntax.md#current-d16) · [D72](decisions/02-types.md#current-d72) ·
[D27](decisions/03-syntax.md#current-d27).

Ограничение участвует в отборе кандидатов перегрузки. Кандидат
отбрасывается, если подстановка не удовлетворяет ограничению.
При нескольких подходящих кандидатах применяются правила D84 и D464.
Особый выбор между одинаковыми формами `[T]` и `[T consume]`
определён в [D464](decisions/10-overloading.md#current-d464).

### Множества типов

`type Numeric set int | f64` задаёт множество типов по их идентичности.
`[T Numeric]` требует принадлежности к этому множеству. Объявленный
`newtype` входит в множество только при явном перечислении.
Множества можно включать друг в друга. При раскрытии убираются
повторы, а цикл даёт `E_TYPE_SET_CYCLE`. Знаковые и беззнаковые
типы могут быть членами одного множества.

Для сочетания множества с протоколом используйте
`[T Numeric + Measured]`. Допускается одно множество и несколько
протоколов. [D310](decisions/02-types.md#current-d310).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_protocol_bound_example.nv -->

```nova
module standalone.spec_protocol_bound_example

type Measured protocol {
    @size() -> int
}

type Box { width int }
fn Box @size() -> int => @width

fn spec_measured_size[T Measured](x T) -> int => x.size()
fn spec_dynamic_size(x Measured) -> int => x.size()

type Numeric set int | f64
fn spec_twice[T Numeric](x T) -> T => x + x

fn main() Io -> () {
    ro box = Box { width: 7 }
    println(spec_measured_size(box))
    println(spec_dynamic_size(box))
    println(spec_twice(21))
}
```

## Интерполяция строк — `"... ${expr} ..."`

В обычном строковом литерале `${expr}` вставляет представление
значения через `Display`. Примитивы реализуют этот протокол.
Для пользовательского типа укажите `#impl(Display)`. Чтобы задать
формат, объявите метод `@display(mut f Fmt)` по
[D422](decisions/02-types.md#current-d422) и [D186](decisions/02-types.md#current-d186).

Стандартный `Display` для записи выводит её поля по порядку, например
`Point(1, 2)`. Для отображения имён полей используйте `${x:?}` и протокол
`Debug` (D422 §4, D109). В `#impl` укажите хотя бы один протокол.
Несколько протоколов разделяются знаком `+`, например `#impl(Display + Equal)`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_interpolation_example.nv -->

```nova
module standalone.spec_interpolation_example

#impl(Display)
type Point { x int, y int }

fn main() Io -> () {
    ro p = Point { x: 1, y: 2 }
    println("point: ${p}")
    println("literal: \${p}")
    println("\xE9")
}
```

[D467](decisions/03-syntax.md#current-d467) разрешает экранирования
`\n \t \r \\ \" \0 \$ \xNN \u{H…}`. Обратная косая черта перед переносом строки
продолжает литерал и пропускает начальные пробелы следующей строки.
Последовательность `\${` выводит буквальные символы `${`.
Форма `\xNN` задаёт кодовую точку U+00NN. Для последовательности
байтов используйте `[]u8` по D367.
[D44](decisions/03-syntax.md#current-d44).

## Шаблонные литералы

Если перед открывающей обратной кавычкой указано имя, компилятор
вызывает эту функцию. Первый аргумент, `parts []str`, содержит
сегменты текста. Второй, `args []T`, содержит вычисленные значения
вставок `${expr}`. Сегментов на один больше, чем значений.
Тип результата задаёт функция.
[D48](decisions/03-syntax.md#current-d48)

Литерал без имени интерполирует значения в строку. Внутри обратных
кавычек можно писать несколько строк. Компилятор нормализует отступы
и окончания строк. Экранируются обратная кавычка, обратная косая черта
и доллар. Остальные последовательности с обратной косой чертой
сохраняются как текст. [D467](decisions/03-syntax.md#current-d467)

Для массива байтов из шестнадцатеричных цифр используйте
`x"deadbeef"` (D412). Пример ниже выводит число байтов `4`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_tagged_template_example.nv -->

```nova
module standalone.spec_tagged_template_example

fn describe(parts []str, args []int) -> str =>
    "${parts[0]}[${args[0]}]${parts[1]}"

fn main() Io -> () {
    ro count = 7
    ro tagged = describe`count=${count}.`
    ro raw = `path: C:\new`
    ro bytes = x"deadbeef"
    println(tagged)
    println(raw)
    println(bytes.len())
}
```

## Эффекты в сигнатуре

Перечислите эффекты после параметров и перед `->`. Сигнатура учитывает
прямые операции и необработанные типизированные отказы. Проверки
транзитивных эффектов и операторы `?`, `!!` и `??` описаны на
[странице эффектов](effects.ru.md).

## Обработчики эффектов

Объявите обработчик через `effect X { … }`. Для каждой операции явно
укажите тип результата. Обычный возврат даёт значение вызова операции.
Чтобы выйти из внешнего блока `with` со значением, используйте
`interrupt v`. В одном блоке `with` несколько связок
`эффект = обработчик` можно перечислить через запятую перед телом.
[D61](decisions/04-effects.md#current-d61) · [D434](decisions/04-effects.md#current-d434) ·
[Исполняемый пример](effects.ru.md#объявление-эффекта-и-обработчика).

## Ограничение эффектов

Блок `forbid Net, Fs { … }` ограничивает эффекты в своём теле.
Правила проверки вызовов и установки обработчиков описаны в
[главе об эффектах](effects.ru.md) и [D63](decisions/04-effects.md#current-d63).

## Конкурентность

Правила `spawn`, `supervised`, `parallel for`, `detach` и `select`
приведены в главе [«Конкурентность»](concurrency.ru.md).

## Контракты

`requires` задаёт предусловие функции, а `ensures` — постусловие.
В постусловии `result` обозначает возвращаемое значение.

Обычный контракт действует и в режиме разработки, и в релизе.
Оптимизация может снять доказуемо избыточную проверку. Для проверок
только в режиме разработки используйте префикс `#debug`.
[D24](decisions/09-tooling.md#current-d24) ·
[D421](decisions/09-tooling.md#current-d421).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_contract_example.nv -->

```nova
module standalone.spec_contract_example

fn double_positive(x int) -> int
    requires x > 0
    ensures result > x
=> x * 2

fn main() Io -> () {
    println(double_positive(21))
}
```

## Преобразования типов

Оператор `as` задаёт явное приведение по [D54](decisions/03-syntax.md#current-d54).
Для преобразования значения используйте метод исходного типа, например
`x.to_str()`. Имена `T.from_…()` описывают конструкторы по
[D73](decisions/08-runtime.md#current-d73). Неявные преобразования зависят
от ожидаемого типа по [D55](decisions/02-types.md#current-d55) и правил упаковки
по [D496](decisions/02-types.md#current-d496).

[Правила преобразований и исполняемые примеры](conversions.ru.md).

## Паника

Правила об очистке при панике и наблюдении отказов приведены в главах
[«Семантика рантайма»](runtime.ru.md) и [«Эффекты»](effects.ru.md).

## Размещение и передача значений

См. главу [«Семантика рантайма»](runtime.ru.md) о размещении
значений, соглашениях вызова и ограничениях `#realtime nogc`.

## Тестовые блоки

Объявите тест на верхнем уровне как `test "имя" { … }`. Команда
`nova test` выполняет тело. Для подстановки обработчика эффекта
используйте `with`, как в обычной функции.
[D26](decisions/08-runtime.md#current-d26)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_test_block_example.nv -->

```nova
module standalone.spec_test_block_example

type Counter effect {
    fn read() -> int
}

fn read_counter() Counter -> int => Counter.read()

test "the handler supplies a counter value" {
    ro handler = effect Counter {
        read() -> int => 7
    }
    ro result int = with Counter = handler {
        read_counter()
    }
    assert(result == 7)
}
```

## Конвенции именования

| Что | Стиль | Пример |
|---|---|---|
| Типы, эффекты, протоколы, варианты sum | **PascalCase** | `User`, `HashMap`, `Db`, `Hash`, `Some` |
| Generic-параметры | **PascalCase, односимвольные** | `T`, `K`, `V`, `E` |
| Функции, методы (`@name`), параметры, поля | **snake_case** | `parse_url`, `@deposit`, `user_id`, `created_at` |
| Константы (`const`) | **SCREAMING_SNAKE_CASE** | `MAX_PAYLOAD`, `DEFAULT_TIMEOUT` |
| Модули | **snake_case** через точки | `module admin.audit`, `module std.duration` |

Пишите акронимы в PascalCase как обычные слова. Примеры: `Db`,
`Http`, `Json`, `Url`.

В имени модуля после имени корня укажите папки на пути от корня.
Например, в пакете `http` файл `src/server/router.nv` объявляет
`module http.server`. Правила выбора корня и доступа между файлами
описаны в [главе о модулях](modules.ru.md).
[D78](decisions/07-modules.md#current-d78)

**Зарезервированные имена методов** (operator overloading, [D46](decisions/03-syntax.md#current-d46)):
`@plus`, `@minus`, `@times`, `@div`, `@rem`, `@neg`, `@bitand`, `@bitor`,
`@bitxor`, `@bitnot`, `@shl`, `@shr`, `@equal`, `@compare`, `@index`.
Оператор `!` не перегружается.
Не использовать для других целей.

**Договорные конвенции:**
- `T.new(...)` — стандартный конструктор; `T.from(v X)` — имя-конвенция
  конструктора-конверсии ([D73](decisions/08-runtime.md#current-d73); это именно
  конвенция имени, protocol-механики за ней нет);
  `T.from_X(...)` — доменный конструктор когда `from(v)` не передаёт
  смысл (`from_secs`, `from_polar`, `from_imag`).
- `@to_X()` — трансформация в новое владеющее значение, когда вида
  (zero-copy) не существует в принципе (`to_str()`, `to_upper()`,
  D410). `consume @into_X()` — потребляющая передача владения
  (`into_str()`, `into_raw()`, D131). Универсального `v.into()`
  (Rust-style, тип цели из контекста) в Nova **нет** — только
  конкретные именованные методы.
- **Линейность наследуется контейнером** ([D156](decisions/02-types.md#current-d156)): если элемент — must-consume-тип,
  то и коллекция must-consume. `Vec[T consume]` обязан быть потреблён —
  обходом с изъятием (`for consume`), передачей дальше или возвратом;
  проверки «пуст ли контейнер» нет, потому что пустота известна только во
  время выполнения. Форма `Vec[T consume Cleanup[E]]` объявляет собственную
  очистку, обходящую элементы, и по [D432](decisions/02-types.md#current-d432)
  становится аффинной — забыть можно, компилятор вставит вызов. Newtype над
  must-consume типом (`type Tx2 Tx`) — та же обёртка из одного значения и тоже
  must-consume.
- **Пустой `Vec` и пустой срез не выделяют памяти** ([D232](decisions/02-types.md#current-d232)): `Vec[T].new()`
  и `[]T` нулевой длины — нулевой указатель данных, `cap == len == 0`, выделение только при
  первом `push`/`reserve`/`cap(n)`. При `len == 0` указатель не несёт контракта данных: его не
  разыменовывают и не передают источником `memcpy`; на границе FFI пустота — пара `(NULL, 0)`.
  У пустого `str` указатель не нормирован (литерал `""` интернирован), судят по `byte_len()`.
- **Обычный `[T]` принимает только обычные типы** ([D156](decisions/02-types.md#current-d156)): must-consume тип подставляется только в параметр
  `[T consume]`, тело которого компилятор проверяет строго. Контейнер объявляется
  `type Vec[T consume]`; его методы, выбрасывающие или удваивающие элементы, пишутся с обычным
  `[T]` и для must-consume элемента просто недоступны. В таком типе метод с обычным `[T]`
  не берёт `consume x T`: забирающая форма пишется один раз, с `[T consume]`
  (`E_CONSUME_PARAM_UNBOUNDED`). Метод может иметь пару
  форм, различающихся только маркером, — общую `[T consume]` и быструю `[T]`: обычный `T`
  берёт `[T]`, must-consume — `[T consume]`, результат обязан совпадать (пункт 7,
  [D464](decisions/10-overloading.md#current-d464)).
  Порядок (пункт 8): `for consume x in v` идёт с первого элемента по последний, а очистка
  контейнера с `Cleanup` — с последнего по первый, LIFO как у `defer` (D161).
- **Автоматическая очистка.** Если тип объявляет `@cleanup` без
  эффектов, компилятор вставляет вызов очистки для привязки
  `consume x = expr` с одним именем и для параметра `consume`.
  Вызов выполняется на выходе, если привязка всё ещё владеет ресурсом.
  Правило для параметра оставляет открытым вопрос об автоматической
  очистке получателя `consume`. Для привязок из `while Pat = expr`,
  результата области `consume` и типизированных параметров замыканий
  и операций обработчика действует обязательство потребления.
  [D133](decisions/02-types.md#current-d133) →
  [D432](decisions/02-types.md#current-d432)
- **Доступ только для чтения через псевдоним.** Если локальная
  привязка ссылается на значение через имя с доступом `ro`, доступ
  через привязку тоже остаётся `ro`. Это относится к `ro al = v`,
  `ro f = v.field` и `ro e = v[i]`. Компилятор запрещает вернуть
  такой псевдоним как изменяемый, включая результат ветки `if`
  или `match`. Новое значение, например результат `.clone()`,
  сохраняет собственный режим доступа.
- **Элементы кортежа.** Если вы возвращаете псевдоним в кортеже,
  компилятор проверяет доступ по объявленному типу элемента.
  Для `fn wrap(v []int) -> ([]int, int) => (v, v.len())` компилятор
  выдаёт `E_READONLY_COERCE`. Укажите результат `(ro []int, int)`.
  Проверка допускает элемент с типом `ro`, новое значение и
  полностью стековое значение.
  [D246](decisions/02-types.md#current-d246)
- **Кортеж с именованными полями.** Передавайте обязательные поля по
  позиции, а поля со значением по умолчанию — по имени. Объявляйте поля
  со значением по умолчанию после обязательных. Компилятор отклоняет
  `type BadOrder(a int = 7, b int)`, как и `fn g(x int = 0, y int)`.
  Разбирайте кортеж по именам через `{ x, y }`. Форма `(x, y)`
  предназначена для кортежа с позиционными полями.
  [D102](decisions/03-syntax.md#current-d102) ·
  [D215](decisions/02-types.md#current-d215) →
  [D482](decisions/02-types.md#current-d482)
- **Анонимный кортеж с именованными компонентами.** В сигнатуре
  `fn loc() -> (file str, line int)` тип результата включает имена
  компонентов. Типы `(file str, line int)` и `(path str, line int)`
  различаются. Создавайте значение по позиции, обращайтесь к полю
  по имени (`l.file`) и разбирайте кортеж через `{ file, line }`.
  [D469](decisions/02-types.md#current-d469)
- **Три уровня строгости владения, и на типе доступны два**
  ([D447](decisions/02-types.md#current-d447)): обычный тип копируется
  свободно; `type X consume` — must-consume, обязан быть израсходован на
  каждом пути выхода ([D133](decisions/02-types.md#current-d133)); `#no_copy type X` —
  **аффинный: нельзя связать вторым именем, но забыть можно**. Третья форма
  закрывает случай, где обязанность расхода бессмысленна — значение со
  счётчиком внутри не выделяет памяти и закрывать в нём нечего, а копировать
  его нельзя, потому что каждая копия стала бы отдельным счётчиком.
  Признак **объявляется, а не выводится**: структурная проверка увидит
  внутри обычное число и заключит «копировать безопасно» — семантика
  противоречит составу полей.
- `Display`/`@display(mut f Fmt)` — представление в строку для
  `${expr}`-интерполяции; голое `${x}` требует `#impl(Display)`
  ([D422](decisions/02-types.md#current-d422), [D186](decisions/02-types.md#current-d186)).
- `@hash()` — хеш, `@clone()` — копия, `@iter()`/`@next()` — iterator.
- **Имена ошибок** ([D30](decisions/03-syntax.md#current-d30)) — с типом / доменом:
  `ParseComplexError`, `ParseIntError`, `DbError`, `OverflowError`.
  Не использовать generic `ParseError`, `ValueError`, `Exception` —
  коллизии импорта, неоднозначность для AI.

Конвенция `@as_X()`, `@is_X()` **не вводится** — дублирует
существующие механизмы:
- `@as_X()` дублирует keyword `as` (D54) для дешёвых cast'ов или
  `X.from` для нетривиальных.
- `@is_X()` дублирует `v is X` (D54): для sum-типов и `any`
  оператор `is` работает напрямую (`shape is Circle` или квалифицированно
  `shape is Shape.Circle` — квалификатор называет суммарный тип значения по D54,
  `arg is int` для `arg any`). Для извлечения значения варианта
  с биндингом — `if X(n) = v` (D34).
- Приватность поля — модификатор `priv`; `_`-префикс для «приватности
  по договору» в Nova не используется (подробно —
  [«Видимость: export»](#видимость-export-для-публичных-деклараций) ниже).
- Test-имена — строки естественного языка: `test "insert and get"`,
  не `"test_insert_and_get"`.

### Встроенные имена и типы

`Self` обозначает тип получателя в методе или тип, удовлетворяющий
протоколу. `any` допускает любое значение, а `never` обозначает
результат выражения, которое не возвращает управление.
[D66](decisions/02-types.md#current-d66) · [D54](decisions/03-syntax.md#current-d54)

Прелюдия предоставляет `Option[T]`, `Result[T, E]`,
`RuntimeError` и другие общие типы. `Effect[E]` — тип значения
обработчика. Имена эффектов и их употребление описаны в
[главе об эффектах](effects.ru.md). `CallerLoc` описан в
[главе о рантайме](runtime.ru.md).
[D26](decisions/08-runtime.md#current-d26) · [D50](decisions/06-concurrency.md#current-d50) ·
[D172](decisions/06-concurrency.md#current-d172) · [D468](decisions/08-runtime.md#current-d468).

Типы `int`, `uint`, `i8`, `i16`, `i32`, `i64`,
`u8`, `u16`, `u32`, `u64`, `f32`, `f64`, `str`, `bool`
и `char` пишутся строчными буквами. Символьный литерал
заключается в одинарные кавычки. Для управляющего символа
используйте допустимую escape-последовательность по
[D481](decisions/03-syntax.md#current-d481).
[Проверка экранирования символов](../spec_tests/conformance/standalone/d481_char_escapes.nv).
