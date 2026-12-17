# Семантика рантайма

> Русская и английская редакции имеют равную силу.

## Память и владение ресурсами

Nova управляет памятью по умолчанию. Владение ресурсом определяет,
когда значение доступно и когда выполняется очистка.
[D6](decisions/05-memory.md#current-d6)

Функция с параметром `consume` или метод с получателем `consume`
принимает владение. После передачи исходная привязка недоступна.
Локальную владеющую привязку объявляют как `consume x = expr`.
[D131](decisions/05-memory.md#current-d131) · [D180](decisions/05-memory.md#current-d180)

Если для привязки действует обязательство потребления, потребите
или передайте значение на каждом пути выхода. Если тип объявляет
`@cleanup` без эффектов, для привязки `consume x = expr` с одним
именем, параметра `consume` функции или замыкания и результата области
`consume` компилятор вставляет вызов очистки.
Вызов выполняется на выходе, если привязка всё ещё владеет ресурсом.
[D133](decisions/02-types.md#current-d133) → [D432](decisions/02-types.md#current-d432)

## Очистка области

`defer { … }` регистрирует действие очистки для окружающей области.
При выходе действия выполняются в порядке, обратном регистрации,
в том числе при возврате, отказе, панике и прерывании.
Завершение процесса через `exit` пропускает очистку областей.
[D314](decisions/03-syntax.md#current-d314)

Используйте `consume x = expr { … }`, чтобы связать ресурс на время
области, или `consume x { … }` для существующей владеющей привязки.
Если при выходе область всё ещё владеет ресурсом, она очищает его
один раз. После передачи владения ресурс очищает новый владелец.
[D188](decisions/03-syntax.md#current-d188) → [D314](decisions/03-syntax.md#current-d314)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_cleanup_order_example.nv -->

```nova
module standalone.spec_cleanup_order_example

fn work() Io -> int {
    defer { println("first cleanup") }
    defer { println("second cleanup") }
    println("body")
    return 7
}

fn main() Io -> () {
    ro result = work()
    println(result)
}
```

## Паника и завершение процесса

`panic` и `assert` доступны в каждом модуле. Нарушение
утверждения вызывает панику. При выходе из областей из-за паники
выполняется очистка.
[D13](decisions/08-runtime.md#current-d13) · [D314](decisions/03-syntax.md#current-d314)

[Проверка паники и очистки](../spec_tests/conformance/standalone/p679_assert_message_survives_cleanup.nv).

## Режимы параметров и поля

Параметр без модификатора имеет режим `ro`. Режим `mut` разрешает
изменение значения у вызывающего, а `consume` передаёт владение.
Для присваивания полю требуется изменяемый доступ. Поле `ro`
нельзя изменить даже через изменяемую привязку. [D32](decisions/02-types.md#current-d32) ·
[D36](decisions/02-types.md#current-d36) → [D175](decisions/02-types.md#current-d175)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_parameter_modes_example.nv -->

```nova
module standalone.spec_parameter_modes_example

type Account {
    ro id int
    balance int
}

fn deposit(mut account Account, amount int) {
    account.balance += amount
}

fn read_balance(account Account) -> int => account.balance

fn main() Io -> () {
    mut account = Account { id: 1, balance: 100 }
    deposit(account, 50)
    println(read_balance(account))
}
```

## Размещение и передача значений

По D488 анализ убегания определяет, переживёт ли значение кадр.
Неубегающее значение размещается на стеке. Возвращаемое составное
значение может строиться в буфере вызывающего по D473.
[D473](decisions/08-runtime.md#current-d473) → [D488](decisions/02-types.md#current-d488)

Параметр, получатель и результат в режиме `ro` передаются копией
до трёх машинных слов включительно. Для больших значений используется
указатель на место у вызывающего. Параметр и получатель `mut`
передаются указателем независимо от размера.
[D32](decisions/02-types.md#current-d32) → [D488](decisions/02-types.md#current-d488)

Функция с `#realtime nogc` подчиняется ограничениям D172 на
приостановку и выделение памяти. [D172](decisions/06-concurrency.md#current-d172)

Правила явных областей выделения памяти описаны в
[D6](decisions/05-memory.md#current-d6).

## Место вызова

`caller_loc()` даёт запись `CallerLoc` с путём файла и номером
строки выражения. Если это значение по умолчанию параметра,
место берётся из вызова функции. Чтобы сохранить исходное место
в цепочке обёрток, передавайте запись явно следующей функции.
Если постусловие `ensures` нарушено, диагностика указывает на
функцию, результат которой проверяет постусловие. [D468](decisions/08-runtime.md#current-d468)

[Проверка мест вызова](../spec_tests/conformance/standalone/m280_e1_caller_loc_here.nv).

## Внешние функции

Функцию рантайма Nova объявляют через `extern "nova" fn`.
Для обращения к символу C по его точному имени пишут `extern "C" fn`.
Обе формы записывают без тела. Прежнюю запись `external fn`
компилятор отклоняет с `E_EXTERNAL_FN_RETRACTED`.
[D82](decisions/08-runtime.md#current-d82) → [D282](decisions/08-runtime.md#current-d282)
