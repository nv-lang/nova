# Patch. Контроль применения изменения к непустой модели

> [Исследование Nova](README.md). Предложения и пробы, статус языка уточняйте по спецификации.

В плане 04 на befd735 уже требовалась отдельная политика присутствия для Patch. На 99b372b проверялся [ручной аналог Update](projection-json.ru.md) с обычным декодером D342. Наличие трёх строк в таблице требований не означало прохождение трёх сценариев в готовом Patch. В этой пробе сравниваются значения после применения, а не только JSON.

## Наблюдения

Windows, Oracle 0.1.18, Clang. В начале nextLabel равно строке before. Один раз разбираем JSON. Сравниваем применение исходного изменения в памяти, результата штатного декодирования записи и результата явной проверки наличия ключа.

| JSON | В памяти | Обычная запись | С учётом присутствия |
|---|---|---|---|
| `{}` | "before" | "before" | "before" |
| `{"nextLabel":null}` | null | "before" | null |
| `{"nextLabel":""}` | "" | "" | "" |
| `{"nextLabel":"next"}` | "next" | "next" | "next" |

Расхождение возникает при чтении записи. Внешний None и Some(None) становятся неразличимы. Пропуск внешнего None при записи сам по себе проблему чтения не решает. Сохраняем D342 для обычной записи. Для Patch определяем отсутствие ключа в кодеке содержащей записи, а присутствующее значение декодируем как исходный тип поля и только затем оборачиваем в Some. Для исходного bool вход null должен дать отказ, для Option[str] — допустимую очистку. Проверять всю команду до применения. Пример ниже обрабатывает только корректные входы и одно поле.

## Воспроизведение

Отдельная папка с nova.toml из [предыдущей пробы](projection-json.ru.md). Выполнить `nova check main.nv`, `nova build main.nv -o proof.exe`, затем `.\proof.exe`. В каждой группе из четырёх строк сначала выводится JSON изменения, затем три результата из таблицы.

```nova
module main
import std.encoding.serde.{json_from_value, json_encode}
import std.encoding.json.{Json}

#impl(Serialize + Deserialize)
type Update value {
    #serde(rename = "nextLabel", skip_serializing_if = "is_none")
    next_label Option[Option[str]]
}

fn apply(change Option[Option[str]]) -> Option[str] {
    if Some(v) = change { return v }
    Some("before")
}

fn probe(change Option[Option[str]]) Io -> () {
    ro enc = json_encode(Update { next_label: change })!!
    ro root = Json.parse(enc)!!
    ro dec = json_from_value[Update](root)!!
    ro obj = root.object()!!
    mut explicit Option[Option[str]] = None
    if Some(raw) = obj.get("nextLabel") {
        if raw.is_null() {
            explicit = Some(None)
        } else {
            explicit = Some(Some(raw.str()!!))
        }
    }
    println(enc)
    println(json_encode(apply(change))!!)
    println(json_encode(apply(dec.next_label))!!)
    println(json_encode(apply(explicit))!!)
}

fn main() Io -> () {
    ro absent Option[Option[str]] = None
    probe(absent)
    probe(Some(None))
    probe(Some(Some("")))
    probe(Some(Some("next")))
}
```

Два отдельных ограничения были замечены в промежуточных вариантах на 0.1.18. Прямой вызов probe(None) проходил check, но в C появлялся NovaOpt_nova_int вместо NovaOpt_NovaOpt_nova_str. В варианте с json_from_value[Option[str]](raw) линковщик сообщил об отсутствующем Nova_NovaArray_nova_int_static_deserialize. Для итогового контроля явно типизирован absent и разобраны null и строка через JsonValue. На новых версиях Oracle эти два ограничения не проверялись.

## Что упростить в планах

1. Для операторов сохранить @contains. В реализации Patch получать значение и факт присутствия одним get. Отдельная пара contains и индексирование потребовала бы двух обращений.
2. Для атрибутов сохранить различие между явно заданным параметром и итоговым значением после defaults. Это применимо и к объединению нескольких #ui. Не вводить ещё один признак присутствия в каждое значение модели.
3. Для проекции сохранить в специализации соответствие исходной декларации, выходного имени и допустимых входных имён. Не вычислять их повторно по строкам. Вход с основным ключом и его alias для одного поля отклонять до применения.
4. Для Patch оставить внешний Option. При уже существующем Option получается три состояния. Не добавлять новый тип в ядро Nova. Partial описывает набор необязательных значений и не заменяет Patch при очистке. Для исходных типов с несколькими уровнями Option, допускающими неоднозначное представление JSON, требовать явного кодека или отказа при построении автоматического кодека.
5. Кодек проверяет присутствие, модель применяет проверенные данные, NovaUI получает полную строку. Сравнивать результат применения к непустой модели, в том числе сохранение старого значения при пропуске. Дополнительно нужны неизвестный ключ, дубликат через alias, ошибка второго поля после корректного первого и проверка отсутствия частичной записи.

У [serde_with](https://docs.rs/serde_with/latest/serde_with/rust/double_option/index.html) пропуск обрабатывается на уровне поля, [реализация](https://github.com/jonasbb/serde_with/blob/master/serde_with/src/rust.rs) оборачивает успешно прочитанное значение в Some. [JsonNullable](https://github.com/OpenAPITools/jackson-databind-nullable) задаёт отдельную обёртку, [Pydantic](https://docs.pydantic.dev/latest/concepts/serialization/#excluding-and-including-fields-based-on-their-value) ведёт множество явно заданных полей. [Protobuf](https://protobuf.dev/programming-guides/field_presence/#considerations-for-merging) требует явного присутствия либо отдельной маски для слияния значений по умолчанию. Для Nova достаточно уже выбранного внешнего Option при корректной обработке объекта.

Это типизированное поверхностное изменение модели. [JSON Merge Patch](https://www.rfc-editor.org/rfc/rfc7396.html#section-2) определяет удаление ключа и рекурсивное слияние объектов. [JSON Patch](https://www.rfc-editor.org/rfc/rfc6902.html#section-4) описывает последовательность операций. Совместимость с этими форматами не заявляется.
