# Модули

> Русская и английская редакции имеют равную силу.

## Границы модулей

Модулем может быть файл или каталог с несколькими файлами.
Файлы одного каталога-модуля образуют общее пространство имён и
объявляют одно имя модуля. Например, файлы в `app/admin/` объявляют
`module app.admin`. Модуль во вложенном каталоге имеет собственное
пространство имён. Для доступа к его членам используйте импорт.
[D29](decisions/07-modules.md#current-d29)

В `[lib] src` укажите `"."` для корня пакета или `"src"` для
каталога исходников. Компилятор отклоняет другие значения. Файлы
непосредственно в корне объявляют модуль с именем корня и видят
друг друга без импорта. Сегмент `src` в имя модуля не входит.
Если приложение не объявляет имя библиотеки, используйте имя каталога,
который содержит `src`. Например, в каталоге `http_proxy_chain`
файлы `src/*.nv` объявляют `module http_proxy_chain`, а файлы
`src/app/*.nv` — `module http_proxy_chain.app`.
[D78](decisions/07-modules.md#current-d78)

Циклический импорт модулей разрешён. Компилятор собирает объявления
перед разрешением имён в телах.
[D29](decisions/07-modules.md#current-d29) → [D291](decisions/07-modules.md#current-d291)

[Проверка вложенного модуля](../spec_tests/conformance/standalone/nested_module_two_levels_pos.nv).

## Импорт и реэкспорт

Используйте `import path.mod.{Item}`, чтобы ввести в область видимости
имя публичного члена. Запись `import path.mod` даёт доступ к членам
через `mod`. Чтобы выбрать другой квалификатор, укажите
`import path.mod as alias`. Псевдоним, совпадающий с последним
сегментом пути, отклоняется.
[D29](decisions/07-modules.md#current-d29) → [D289](decisions/07-modules.md#current-d289)

Относительные пути с `./` или `../` отсчитываются от каталога
импортирующего файла и остаются внутри пакета.
[D29](decisions/07-modules.md#current-d29)

Чтобы реэкспортировать отдельные имена, используйте
`export import path.mod.{Item}`. Реэкспорт целого модуля без
перечисления имён отклоняется.
[D29](decisions/07-modules.md#current-d29) → [D288](decisions/07-modules.md#current-d288)

В примере один модуль импортирован тремя способами. Первый импорт
позволяет писать `utf16.is_high_surrogate(...)`, второй задаёт
псевдоним `encoding`. Третий импорт вводит только имя
`is_low_surrogate`, поэтому вызов пишется без квалификатора.
Программа печатает `true`, `false` и `true`.

<!-- nova-example: ../spec_tests/conformance/standalone/spec_import_forms_example.nv -->

```nova
module standalone.spec_import_forms_example

import std.encoding.utf16
import std.encoding.utf16 as encoding
import std.encoding.utf16.{is_low_surrogate}

fn main() Io -> () {
    println(utf16.is_high_surrogate(0xD800))
    println(encoding.is_high_surrogate(65))
    println(is_low_surrogate(0xDC00))
}
```

[Проверка квалификатора и псевдонима](../spec_tests/conformance/standalone/d289_import_last_segment.nv) ·
[Проверка относительного импорта и псевдонимов](../spec_tests/conformance/standalone/p1419_import_alias_file_local/p1419_import_alias_file_local.nv).

## Разрешение имён

Выборочный импорт и квалифицированный путь к одному члену разрешаются
в одно объявление. При ошибке поиска диагностика указывает на первый
неразрешившийся сегмент. [D479](decisions/07-modules.md#current-d479)

При выборе функции компилятор сначала фильтрует объявления по целевой
ОС. Неактивная локальная функция оставляет доступными активные
импортированные кандидаты. Правило применяется к свободным функциям,
статическим функциям и методам.
[D29](decisions/07-modules.md#current-d29) → [D495](decisions/07-modules.md#current-d495)

## Видимость

| Объявление | Где доступно |
|---|---|
| `priv(file)` | В том же файле |
| `priv` или без модификатора | В том же модуле |
| `priv(package)` | Во всех модулях того же пакета |
| `export` | В импортирующих модулях |

В публичной сигнатуре или поле указывайте только типы, доступные
коду, который использует объявление. [D5](decisions/07-modules.md#current-d5) → [D47](decisions/07-modules.md#current-d47) ·
[D307](decisions/02-types.md#current-d307) · [D457](decisions/02-types.md#current-d457)

Если тип и поле не задают модификатор видимости поля, поле
публичной записи доступно публично. Чтобы ограничить доступ,
укажите модификатор у поля или задайте видимость полей по
умолчанию в объявлении типа, как в `type Job priv { … }`.
[D220](decisions/02-types.md#current-d220) · [D281](decisions/02-types.md#current-d281)

## Инициализация модульных значений

Модульная привязка `ro` вычисляется один раз до `main`. Если
инициализатор читает другую модульную привязку, та вычисляется первой.
Цикл инициализации даёт `E_MODULE_INIT_CYCLE`.
[D184](decisions/03-syntax.md#current-d184)

Для публичного модульного `ro` указывайте квалифицированное имя
`export ro Type.NAME …`. Публичное объявление с голым именем
отклоняется с `E_EXPORT_RO_UNQUALIFIED`. [D200](decisions/02-types.md#current-d200)

<!-- nova-example: ../spec_tests/conformance/standalone/spec_module_init_example.nv -->

```nova
module standalone.spec_module_init_example

ro second = first + 1
ro first = initial()

fn initial() -> int => 41

fn main() Io -> () {
    println(second)
}
```

## Методы из других модулей

Если метод объявлен в модуле типа получателя, вызывайте его без
отдельного импорта. Для расширяющего метода,
объявленного в другом модуле, явно импортируйте этот модуль.
Конфликт импортированных расширяющих методов даёт неоднозначность.
[D286](decisions/07-modules.md#current-d286) · [D287](decisions/07-modules.md#current-d287)

## Зависимости пакетов

При импорте модуля из другого пакета объявите этот пакет
в `[dependencies]` файла `nova.toml` импортирующего пакета.
Рабочая область объединяет пакеты для сборки. Межпакетный импорт
по-прежнему требует объявления зависимости. Стандартная библиотека
`std` доступна неявно. [D369](decisions/07-modules.md#current-d369)

В манифесте укажите зависимость и источник релизной версии.
Для Git-зависимости можно указать требование к версии.
`nova.lock.toml` записывает выбранную ревизию. Чтобы заменить
источник объявленной зависимости локальной копией, поместите
`[replace]` в `nova.override.toml` корневого пакета. Путь к другому
пакету того же Git-репозитория можно указать прямо в `[dependencies]`.
[D78](decisions/07-modules.md#current-d78) → [D420](decisions/09-tooling.md#current-d420)

Если потребитель и цель пути не находятся в одном Git-репозитории,
Oracle отклоняет прямой `path` с `E_DEP_PATH_OUTSIDE_REPO`. Для
локальной подмены за пределами репозитория используйте
`nova.override.toml` корневого пакета.
[D420](decisions/09-tooling.md#current-d420)
