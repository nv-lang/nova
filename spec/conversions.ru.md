# Преобразования типов

> Русская и английская редакции имеют равную силу.

## Числовые преобразования

Типизированное числовое значение сохраняет свой тип. Чтобы
использовать его в позиции другого числового типа, укажите `as`
или вызовите проверяемый метод. Это относится также к операндам.
Унарный минус принимает знаковый операнд. [D405](decisions/02-types.md#current-d405) ·
[D491](decisions/02-types.md#current-d491)

Целый литерал может принять ожидаемый тип, если представим в нём
точно. Дробный литерал принимает вещественный тип с округлением.
[Правила литералов](syntax.ru.md) · [D44](decisions/03-syntax.md#current-d44) ·
[D489](decisions/02-types.md#current-d489)

### Явные числовые приведения

| Преобразование | Результат |
| --- | --- |
| Расширить знаковое целое до более широкого знакового типа | Расширение знака |
| Расширить беззнаковое целое до типа, который вмещает весь его диапазон | Дополнение нулями |
| Сузить целое или изменить знаковость | Интерпретация младших битов по ширине и знаковости цели |
| Привести `f32` к `f64` | Точное значение |
| Привести `f64` к `f32` | Округление IEEE |
| Привести число с плавающей точкой к целому | Усечение к нулю и ограничение диапазоном цели. NaN даёт ноль. Бесконечности дают границы. |

`int` и `i64` — разные типы. То же относится к `uint` и `u64`.
Используйте между ними `as`, даже если ширина совпадает.
[D54](decisions/03-syntax.md#current-d54) · [D129 и D130](decisions/02-types.md).

### Проверяемые преобразования

Используйте `to_<тип>()`, если нужно обнаружить выход за диапазон
целевого целого типа. Метод возвращает `Result` с
`RangeError.AboveMax` или `RangeError.BelowMin`. Если исходное значение
с плавающей точкой, метод сначала отбрасывает дробную часть к нулю.
Положительная бесконечность даёт `AboveMax`. Отрицательная
бесконечность и NaN дают `BelowMin`.
[D430](decisions/04-effects.md#current-d430).

Пример сравнивает результат `as u8` с ошибкой от `to_u8()`.
Затем он показывает насыщение и результат приведения NaN.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_numeric_cast_example.nv -->

```nova
module standalone.spec_numeric_cast_example

fn main() Io -> () {
    ro n u32 = 300
    println(n as u8)
    match n.to_u8() {
        Ok(_) => println("unexpected value")
        Err(RangeError.AboveMax) => println("out of range")
        Err(_) => println("unexpected error")
    }

    ro f f64 = 70000.5
    println(f as i16)
    ro nan = f64.from_bits(0x7FF8000000000000)
    println(nan as i16)
}
```

[Исполняемый пример](../spec_tests/conformance/standalone/spec_numeric_cast_example.nv).

## Разбор чисел и логических значений

Вызывайте метод преобразования у исходной строки. Методы `to_int()`,
`to_i64()`, `to_u32()` и другие методы для целых чисел возвращают
`Result` с ошибкой `ParseIntError`. Укажите основание в аргументе
`radix:`. По умолчанию основание равно 10. Допустимые основания — от
2 до 36. Если цифра недопустима, метод возвращает
`InvalidDigit { at int }`. Поле `at` содержит смещение байта цифры.
При выходе за диапазон метод возвращает `AboveMax` или `BelowMin`.
[Разбор целых чисел](../std/src/runtime/string/parse.nv) · [D325](decisions/04-effects.md#current-d325).

Для разбора десятичной записи используйте `to_f32()` или `to_f64()`.
Оба метода принимают необязательный знак и показатель степени.
Десятичный разделитель — точка. Пробелы, разделители цифр,
шестнадцатеричная запись, `nan` и `inf` запрещены. Каждый метод
округляет напрямую в свой целевой тип. Если запись некорректна,
`Malformed { at int }` указывает смещение первого недопустимого
байта. [Разбор чисел с плавающей точкой](../std/src/runtime/float_parse/door.nv).

Метод `to_bool()` принимает только `"true"` и `"false"`.
Пустая строка даёт `ParseBoolError.Empty`. Любая другая запись даёт
`ParseBoolError.Invalid`. [Разбор логических значений](../std/src/runtime/string/parse.nv).

## Форматирование значений в строку

Используйте `to_str()`, чтобы получить строковое представление
значения. Для числа с плавающей точкой кратчайший формат формирует
десятичную запись, которая разбирается обратно в то же число.
[D410](decisions/03-syntax.md#current-d410) · [D475](decisions/02-types.md#current-d475).

## `char`, `u8`, `[]u8` и `str`

### Строки и символы

`c.to_str()` кодирует символ UTF-8. Метод `s.to_char()` читает одну
кодовую точку и возвращает `Result[char, ParseCharError]`. Пустая
строка даёт `Empty`, а несколько кодовых точек — `TooManyChars`.
[Реализация разбора](../std/src/runtime/string/parse.nv).

### Целое число в символ

Преобразуйте скалярное значение Unicode вызовом `n.to_char()`.
Метод возвращает `Result[char, CharError]`.

| Ошибка | Условие |
| --- | --- |
| `CharError.BelowMin` | `n < 0` |
| `CharError.AboveMax` | `n > 0x10FFFF` |
| `CharError.Invalid` | `n` входит в диапазон суррогатов `0xD800..=0xDFFF` |

[D54](decisions/03-syntax.md#current-d54) · [Реализация](../std/src/runtime/char.nv).

Пример печатает число из шестнадцатеричной записи, символ `A` и
сообщение об ошибке для суррогата.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_conversions_example.nv -->

```nova
module standalone.spec_conversions_example

fn main() Io -> () {
    match "2a".to_int(radix: 16) {
        Ok(n) => println(n)
        Err(_) => println("invalid integer")
    }

    match (65).to_char() {
        Ok(c) => println(c.to_str())
        Err(_) => println("invalid code point")
    }

    match (0xD800).to_char() {
        Ok(_) => println("unexpected character")
        Err(CharError.Invalid) => println("invalid scalar")
        Err(_) => println("unexpected error")
    }
}
```

[Исполняемый пример](../spec_tests/conformance/standalone/spec_conversions_example.nv).

### `char` → `u8`

Метод `c.to_u8()` возвращает `Result[u8, RangeError]`. Кодовая точка выше `0xFF` даёт `Err(RangeError.AboveMax)`. Для подходящего символьного литерала можно записать `'A' as u8` или `'A' as int` по D54. Тип байта называется `u8` по [D367](decisions/02-types.md#current-d367).

### Преобразования UTF-8

При декодировании `[]u8` компилятор выбирает конкретную перегрузку
по [D84](decisions/10-overloading.md#current-d84). Контракт проверяемого
преобразования задаёт [D325](decisions/04-effects.md#current-d325).

| Вызов | Результат |
|---|---|
| `bs.to_str()` | `Result[str, Utf8Error]`. Поле `byte_offset` содержит смещение ошибки в байтах. |
| `bs.to_str_lossy()` | `str`. Некорректный ввод заменяется символами U+FFFD. |
| `unsafe { bs.to_str_unchecked() }` | `str`. Копирует байты, корректность UTF-8 гарантирует вызывающий. |
| `unsafe { bs.into_str_unchecked() }` | `str`. Потребляет массив и использует его буфер. Корректность UTF-8 гарантирует вызывающий. |

Метод `s.bytes()` возвращает `ro []u8` без копирования по [D410](decisions/03-syntax.md#current-d410).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_utf8_conversion_example.nv -->

```nova
module standalone.spec_utf8_conversion_example

fn decode(bytes []u8) -> str =>
    match bytes.to_str() {
        Ok(s) => s
        Err(err) => "invalid UTF-8 at ${err.byte_offset}"
    }

fn main() Io -> () {
    ro valid []u8 = [0xC3, 0xA9]
    ro invalid []u8 = [65, 0xFF]
    println(decode(valid))
    println(decode(invalid))
    println(invalid.to_str_lossy())
    println(unsafe { valid.to_str_unchecked() })
    ro owned []u8 = [0xC3, 0xA9]
    println(unsafe { owned.into_str_unchecked() })
}
```

---

## Преобразования логических значений

Приведение `bool` к `int`, `u8` или `f64` даёт 1 для `true` и 0 для `false`. Метод `b.to_str()` возвращает `"true"` или `"false"`. Для чтения логического значения из строки используйте `str.to_bool()`. Чтобы проверить, равно ли число нулю, сравните его с нулём явно.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_bool_cast_example.nv -->

```nova
module standalone.spec_bool_cast_example

fn main() Io -> () {
    ro b = true
    ro n = 5
    println(b as int)
    println(b as u8)
    println(b as f64)
    println(b.to_str())
    println(n != 0)
}
```

---

## Newtype и базовый тип

`type Row int` объявляет отдельный тип. Для типизированного
значения используйте явный конструктор `Row(n)` или приведение
`n as Row`. Конструктор принимает значение базового типа.
Приведение `r as int` извлекает представление. Псевдоним
`type Row alias int` сохраняет идентичность базового типа.
[D52](decisions/02-types.md#current-d52) · [D54](decisions/03-syntax.md#current-d54)

В позиции с ожидаемым типом `Row` нетипизированное константное
выражение подчиняется правилам базового типа. Арифметика двух
значений одного числового newtype возвращает этот тип. Литерал
в качестве операнда принимает ожидаемый тип по D489.
[D55](decisions/02-types.md#current-d55)

По D52 конструктор с аргументом того же newtype выдаёт
`E_NEWTYPE_CTOR_SELF`. Отклонение Oracle отслеживается в
[реестре 221.1, №1596](../docs/plans/221.1-bug-sweep.md).

<!-- nova-example: ../spec_tests/conformance/standalone/spec_newtype_conversion_example.nv -->

```nova
module standalone.spec_newtype_conversion_example

type Row int

fn main() Io -> () {
    ro first Row = 40 + 60
    ro underlying int = 7
    ro second = Row(underlying)
    ro third = second + 1
    println(first as int)
    println(third as int)
}
```

## Числовые значения вариантов

Объявите суммарный тип с ключевым словом `enum` по [D406](decisions/02-types.md#current-d406). Приведение `as int` извлекает числовое значение варианта в объявлении ниже. Для преобразования числа в вариант используйте `match` и обработайте числа вне диапазона объявленных вариантов.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_discriminant_example.nv -->

```nova
module standalone.spec_discriminant_example

type ErrorCode enum NotFound = 404 | InternalError = 500

fn main() Io -> () => println(ErrorCode.NotFound as int)
```

---

## Логические условия

Условия `if` и `while`, а также операнды `&&` и `||` имеют тип
`bool`. Для проверки числа используйте, например, `n != 0`.

## Неявные преобразования с `#coerce`

### Функции преобразования ([D429](decisions/02-types.md#current-d429))

Объявите `#coerce` на унарной функции без эффектов, чтобы преобразовать её входное значение к типу результата. В позиции с известным ожидаемым типом укажите входное выражение напрямую. Точное совпадение типов имеет приоритет. На пару типов допускается одно объявление. Компилятор вставляет не более одного преобразования в каждой позиции. Те же правила действуют для обобщённых функций. Оператор `as` следует отдельным правилам преобразования.

- Метод **view** возвращает заём только для чтения без выделения памяти. Позиция должна допускать доступ только для чтения. Например, `str` преобразуется в `ro []u8` через `str @bytes()`. Чтобы получить собственный массив байтов, вызовите `s.bytes().clone()`. Позиция, требующая владения или изменяемого доступа, отклоняет заём с `E_READONLY_COERCE`.
- Метод **finalize** передаёт результат из получателя `consume`. Например, передача `StringBuilder` в позицию типа `str` вызывает `@into_str()` и потребляет построитель. Это действует для аргументов, типизированных привязок, полей, элементов коллекции и возвращаемых значений. Действуют обычные правила использования после потребления и очистки (D131).

### Преобразование в суммарный тип ([D496](decisions/02-types.md#current-d496))

Для уже типизированного значения объявите `#coerce` на целевом суммарном типе. Точное совпадение с суммарным типом имеет приоритет. Иначе должен существовать ровно один вариант с одним параметром, тип которого точно совпадает с типом значения после подстановки параметров типа. Числовое расширение не применяется (D491). Чтобы указать вариант явно, используйте `Type.Variant(value)`.

Исключение D55 разрешает упаковывать скалярные литералы, литералы коллекций, записей и карт в единственный подходящий унарный вариант без атрибута, если ожидаемый тип известен. К уже типизированному значению внутри литерала применяется обычное правило упаковки. Те же условия действуют в каналах ошибок (`throw`, `?`, `??`).

Упаковка стоит столько же, сколько вызов соответствующего конструктора. Представление и размещение определяют D477 и D488. По сведениям D496 реализация в компиляторе ещё предстоит.
Правила размещения и передачи описаны в главе [«Семантика рантайма»](runtime.ru.md).
[D477](decisions/02-types.md#current-d477) → [D488](decisions/02-types.md#current-d488)

---

## Имена преобразований и конструкторов

Чтобы преобразовать существующее значение, объявите метод у исходного
типа. Используйте `to_<цель>()`, если вызывающий сохраняет владение.
Если преобразование может завершиться отказом, возвращайте `Result`.
Для передачи владения используйте конкретный метод `into_<цель>()`
с получателем `consume`.
[D325](decisions/04-effects.md#current-d325) · [D410](decisions/03-syntax.md#current-d410)

Используйте имя вроде `from_polar`, если конструктор принимает
представление, заданное несколькими значениями. Обычный конструктор
называется `Type.new(...)`. Префикс `try_` используйте, если есть
одноимённая безотказная операция без префикса. Эти имена не задают
протоколов преобразования. Объявите каждое направление преобразования
явно. [D73](decisions/08-runtime.md#current-d73) · [D77](decisions/08-runtime.md#current-d77)
