# Совместимость проекций, JSON и NovaUI

> [Исследование Nova](README.md). Предложения и пробы, статус языка уточняйте по спецификации.

Предложение по результатам двух нативных контролей на Oracle 0.1.18. Формы field.serde.name, #attr и инициализаторы сохраняются. Автоматические Pick и Patch ещё не реализованы. Ниже вручную объявлены формы, которые можно проверить действующим компилятором.

## Решения для пяти планов

1. **Принадлежность.** Ключи Pick и Omit проверять по исходным идентификаторам. Имя JSON и alias не становятся дополнительными ключами. Для Ui in field.attrs искать объявление типа даже при false во всех настройках. Сравнение значения с default не определяет присутствие.
2. **Атрибуты.** Оставить три разных факта. field.name — имя Nova. field.attrs[Serde] — только явно заданные на поле параметры. field.serde.name — эффективное имя для записи. Его разрешение не должно создавать фиктивный явный rename. Ключи для чтения и для записи различает и [ProtoJSON](https://protobuf.dev/programming-guides/json/#representation-of-each-type). В Nova сохранять действующие правила принятия входных имён.
3. **Проекция.** Удерживать связь каждого перенесённого поля с его исходной декларацией во время специализации. Для стандартных Pick, Omit, Partial и Patch без явного переименования сохранять выходное имя источника. Не копировать rename_all целиком на все поля новой записи. При Merge у двух источников могут быть разные правила. Если после разрешения получается один ключ для двух полей, требовать диагностику с обеими позициями. Для самостоятельной записи с собственной политикой именования согласовать приоритет отдельно. В [Pydantic](https://docs.pydantic.dev/latest/concepts/alias/#alias-priority) приоритет генератора имён является явной частью договора.
4. **Утилиты.** Семантика отсутствия задаётся при обработке содержащей записи. Для Patch при отсутствии ключа вернуть None, при явном null у исходного Option вернуть Some(None), иначе декодировать исходный тип и обернуть в Some. Для обязательного bool отклонить null. Исходные default и skip_serializing_if не должны превращать явно переданные false, пустую строку или очистку в пропуск. Проверить отдельно повторный Partial и Patch поверх Pick. Сохранить D342 для обычных записей.
5. **Потребитель.** Различать полную строку и изменение. Сначала применить проверенное изменение к текущей модели, затем сформировать полную строку для экрана. В [client/reactive.js](https://github.com/nv-lang/nova-ui/blob/6ba7466187a9e287587e07b8e1aa7ce1361ebec8/client/reactive.js) ключ строки и поля фильтра обязательны, пропущенный флаг скрывает элемент, пропущенный текст очищается, null среди простых значений отклоняется. Непосредственно подставлять JSON частичного изменения в коллекцию нельзя. При ошибке в одном ключе не публиковать частично изменённую модель.

## Промышленная практика

- [Serde](https://serde.rs/field-attrs.html) применяет skip_serializing_if при записи. Для трёх состояний [serde_with](https://docs.rs/serde_with/latest/serde_with/rust/double_option/index.html) отдельно настраивает обработку пропуска и чтение присутствующего поля. Одной проверки внешнего Option перед записью недостаточно.
- [Protocol Buffers](https://protobuf.dev/programming-guides/field_presence/#considerations-for-merging) различает пропуск и явно переданное значение по умолчанию при слиянии. [Pydantic](https://docs.pydantic.dev/latest/concepts/serialization/#excluding-and-including-fields-based-on-their-value) хранит информацию о заданных полях для exclude_unset. В Nova эту информацию уже может представлять внешний Option у Patch. Отдельная маска присутствия для каждой обычной записи не требуется.
- [JSON Schema](https://json-schema.org/understanding-json-schema/reference/annotations) отделяет аннотацию default от заполнения пропусков. Проверять независимость трёх операций Nova — создания записи, декодирования полной модели и применения изменения.

## Воспроизведение

Windows, Oracle 0.1.18, Clang, отдельный каталог с nova.toml и main.nv. В окружении установленного пакета выполнить `nova check main.nv`, `nova build main.nv -o second.exe`, затем `.\second.exe`. Проверка, сборка и запуск завершились кодом 0. Наблюдения относятся к ручному контролю и не означают приёмку будущего синтаксиса.

```toml
[package]
name = "main"
version = "0.1.0"
```

```nova
module main
import std.encoding.serde.{json_decode, json_encode}

#serde(rename_all = "camelCase")
#impl(Serialize)
type Task value {
    can_return bool
    #serde(skip_serializing_if = "is_none")
    next_label Option[str]
}

#impl(Serialize)
type Plain value { can_return bool }

#impl(Serialize)
type Named value {
    #serde(rename = "canReturn")
    can_return bool
}

#impl(Serialize + Deserialize)
type Update value {
    #serde(rename = "canReturn", skip_serializing_if = "is_none")
    can_return Option[bool]
    #serde(rename = "nextLabel", skip_serializing_if = "is_none")
    next_label Option[Option[str]]
}

fn roundtrip(u Update) Io -> () {
    ro enc = json_encode(u)!!
    ro dec = json_decode[Update](enc)!!
    println(enc)
    println(json_encode(dec)!!)
}

fn main() Io -> () {
    println(json_encode(Task { can_return: false, next_label: None })!!)
    println(json_encode(Plain { can_return: false })!!)
    println(json_encode(Named { can_return: false })!!)
    roundtrip(Update { can_return: None, next_label: None })
    roundtrip(Update { can_return: Some(false), next_label: Some(None) })
    roundtrip(Update { can_return: Some(true), next_label: Some(Some("next")) })
}
```

Фактический stdout:

```jsonl
{"canReturn":false}
{"can_return":false}
{"canReturn":false}
{}
{}
{"canReturn":false,"nextLabel":null}
{"canReturn":false}
{"canReturn":true,"nextLabel":"next"}
{"canReturn":true,"nextLabel":"next"}
```

Строки 1–3 показывают, что одно копирование исходного идентификатора теряет имя canReturn. Явный rename служит положительным контролем. Строки 6–7 показывают потерю очистки nextLabel при чтении с последующей записью. Для обычного Update это ожидаемое ограничение D342. У будущего Patch в этом случае обе строки должны содержать nextLabel со значением null. В тестах сравнивать разобранные объекты и проверять наличие ключей, независимо от порядка JSON. Дополнительно сверять фактическую модель до и после применения, включая сохранение неуказанных полей и отказ на некорректном типе.
