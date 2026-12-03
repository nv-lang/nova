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

Для типа `consume` без `@cleanup` каждый путь выхода должен
потребить или передать значение. Если тип объявляет `@cleanup`,
компилятор вставляет очистку на путях, где привязка всё ещё владеет
ресурсом. Вставленный вызов добавляет прямые эффекты окружающей функции.
[D133](decisions/02-types.md#current-d133) → [D432](decisions/02-types.md#current-d432)

## Очистка области

`defer { … }` регистрирует действие очистки для окружающей области.
При выходе действия выполняются в порядке, обратном регистрации,
в том числе при возврате, отказе, панике и прерывании.
Завершение процесса через `exit` пропускает очистку областей.
[D314](decisions/03-syntax.md#current-d314)

Используйте `consume x = expr { … }`, чтобы связать ресурс на время
области, или `consume x { … }` для существующей владеющей привязки.
При выходе ресурс очищается один раз, если область всё ещё им владеет.
Завершённая передача владения переносит обязанность очистки новому
владельцу.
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
