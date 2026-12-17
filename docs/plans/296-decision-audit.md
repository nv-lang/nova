<!-- SPDX-License-Identifier: CC-BY-4.0 -->
# План 296. Разбор решений без прямой ссылки в главах

**Статус:** первичная классификация завершена. Приёмка полноты открыта.

Исходный набор — [167 номеров](296-spec-consolidation.md#остаток-обратной-сверки)
на `93feb8365`. Каждый номер входит в одну строку. Повтор ссылки в одной
ячейке ведёт к поправке или другому употреблению номера. В частности,
D218 в журнале типов и в журнале рантайма означает разные вещи.
Упоминание номера не заменяет проверку условий, исключений и результата.

Для дополненных правил ссылки RU и EN ведут к тексту, для остальных —
к разделу, с которого нужно начать проверку. «Частично» отмечает уже
найденную часть правила, «Пробел» — недостающую тему, «Проверить» —
неустановленную полноту. Пометки «Библиотека», «Инструменты» и «Механизм»
разделяют области ответственности. Из них нельзя заключить, что все
наблюдаемые последствия для языка уже описаны. Отсутствие раздела
означает, что строка относится к контексту, внутреннему устройству
или снятым формам.

## Распределение по основной задаче

- Проверить — 26.
- Пробел — 7.
- Частично — 18.
- Механизм — 32.
- Снято — 10.
- Дополнено — 10.
- Разные темы — 1.
- Библиотека — 40.
- Контекст — 6.
- Инструменты — 17.

## Решения и места сверки

| Решения | Статус | Раздел | Что сверять |
|---|---|---|---|
| [D109](../../spec/decisions/02-types.md#L15496) [D109](../../spec/decisions/08-runtime.md#L3508) [D109](../../spec/decisions/08-runtime.md#L3675), [D237](../../spec/decisions/02-types.md#L15456) | Проверить | [RU](../../spec/syntax.ru.md#L691) · [EN](../../spec/syntax.md#L663) | Встроенные методы и имена протоколов. Для D109 учитывать также поправки в журнале рантайма и правила структурного равенства. |
| [D110](../../spec/decisions/02-types.md#L4851), [D111](../../spec/decisions/09-tooling.md#L1855), [D112](../../spec/decisions/09-tooling.md#L1926), [D113](../../spec/decisions/09-tooling.md#L1977) | Пробел | [RU](../../spec/syntax.ru.md#L1922) · [EN](../../spec/syntax.md#L1859) | Описать видимость ghost-состояния, допущения, статические проверки, кванторы и строгий режим модуля с учётом актуальной грамматики. |
| [D119](../../spec/decisions/02-types.md#L5517) | Частично | [RU](../../spec/syntax.ru.md#L1436) · [EN](../../spec/syntax.md#L1387) | Позиция параметров метода показана. Проверить сочетание параметров получателя и собственных параметров метода. |
| [D122](../../spec/decisions/02-types.md#L4901), [D123](../../spec/decisions/02-types.md#L4966), [D135](../../spec/decisions/02-types.md#L7610), [D300](../../spec/decisions/02-types.md#L17169), [D315](../../spec/decisions/02-types.md#L17309), [D354](../../spec/decisions/02-types.md#L5346), [D368](../../spec/decisions/02-types.md#L5657) | Механизм | — | Выбор реализации, специализация кортежей, объявления C и представление разрешённых типов. Отсутствие молчаливой подстановки проверять на уровне компилятора. |
| [D163](../../spec/decisions/02-types.md#L7320) | Снято | — | Форма needs снята. Не переносить её из старого текста в объявления внешних функций. |
| [D164](../../spec/decisions/02-types.md#L7474) | Проверить | [RU](../../spec/modules.ru.md#L106) · [EN](../../spec/modules.md#L100) | Проверить видимость потребляющих методов на границе модуля и пакета отдельно от внутренних имён символов. |
| [D182](../../spec/decisions/02-types.md#L8773) | Дополнено | [RU](../../spec/modules.ru.md#L208) · [EN](../../spec/modules.md#L201) | Возврат того же параметризованного типа через Self. У примитивного получателя допустимо имя типа. |
| [D214](../../spec/decisions/02-types.md#L9797) | Частично | [RU](../../spec/runtime.ru.md#L330) · [EN](../../spec/runtime.md#L321) | Встроенный ptr снят. Для адресов используются типизированные указатели. Отдельно проверять кортежи ABI и непрозрачные дескрипторы. |
| [D218](../../spec/decisions/02-types.md#L13846) [D218](../../spec/decisions/08-runtime.md#L5159) [D218](../../spec/decisions/08-runtime.md#L6755) | Разные темы | — | Снятие в журнале типов относится к Slice и MaybeUninit. Под тем же номером в рантайме описан вынос инвариантов цикла, к нему снятие не относится. |
| [D221](../../spec/decisions/02-types.md#L12706) | Проверить | [RU](../../spec/syntax.ru.md#L1224) · [EN](../../spec/syntax.md#L1177) | Сопоставить чтение закрытого поля в шаблоне и перенос поля раскрытием с правами инициализации записи. |
| [D222](../../spec/decisions/02-types.md#L12881) [D222](../../spec/decisions/02-types.md#L14635) | Частично | [RU](../../spec/syntax.ru.md#L982) · [EN](../../spec/syntax.md#L940) | Поправка снимает модификаторы полей кортежа. Проверить запрет E_TUPLE_NO_PRIV отдельно от требований к реализации протокола. |
| [D224](../../spec/decisions/02-types.md#L13083) | Дополнено | [RU](../../spec/modules.ru.md#L143) · [EN](../../spec/modules.md#L137) | Развести разрешение для функции и доступ методов к одному полю записи. |
| [D225](../../spec/decisions/02-types.md#L13229) [D225](../../spec/decisions/02-types.md#L14644) | Снято | — | Снято переключение видимости всего именованного кортежа. Не распространять снятие на записи. |
| [D226](../../spec/decisions/02-types.md#L13352) | Проверить | [RU](../../spec/syntax.ru.md#L1080) · [EN](../../spec/syntax.md#L1036) | Сверить int для длины, вместимости и индекса с типами аргументов библиотечных операций. |
| [D228](../../spec/decisions/02-types.md#L14650) [D228](../../spec/decisions/02-types.md#L14763) | Частично | [RU](../../spec/runtime.ru.md#L375) · [EN](../../spec/runtime.md#L365) | Размещение и передача определяются D488. Не возвращать старый безусловный выбор стека. |
| [D231](../../spec/decisions/02-types.md#L15649) | Библиотека | [RU](../../spec/runtime.ru.md#L5) · [EN](../../spec/runtime.md#L5) | RawMem, границы освобождения памяти и времени жизни. Перечень функций относится к API аллокатора. |
| [D259](../../spec/decisions/02-types.md#L16277), [D260](../../spec/decisions/02-types.md#L16374), [D264](../../spec/decisions/02-types.md#L16502), [D284](../../spec/decisions/02-types.md#L16983), [D290](../../spec/decisions/02-types.md#L17014), [D373](../../spec/decisions/02-types.md#L17207) [D373](../../spec/decisions/02-types.md#L17278) [D373](../../spec/decisions/02-types.md#L17295) | Библиотека | [RU](../../spec/syntax.ru.md#L1080) · [EN](../../spec/syntax.md#L1036) | Конструкторы Vec, итераторы, сборка коллекций, поиск и сортировка. Сверить общие правила диспетчеризации отдельно от каталога методов и выбора алгоритма. |
| [D277](../../spec/decisions/02-types.md#L16573) | Механизм | [RU](../../spec/runtime.ru.md#L375) · [EN](../../spec/runtime.md#L365) | Мономорфизация записей. Видимые гарантии передачи значения проверять по D488. |
| [D327](../../spec/decisions/02-types.md#L17716) | Проверить | [RU](../../spec/conversions.ru.md#L182) · [EN](../../spec/conversions.md#L173) | Различать кодовую точку u32, char и байтовое смещение int. |
| [D340](../../spec/decisions/02-types.md#L18045), [D341](../../spec/decisions/02-types.md#L18055), [D342](../../spec/decisions/02-types.md#L18067), [D344](../../spec/decisions/02-types.md#L18071), [D345](../../spec/decisions/02-types.md#L18075), [D346](../../spec/decisions/02-types.md#L18162) | Проверить | [RU](../../spec/syntax.ru.md#L982) · [EN](../../spec/syntax.md#L940) | Разделить библиотечную модель данных, JSON и синтез методов компилятором. Для политики неизвестных полей учесть D436. |
| [D355](../../spec/decisions/02-types.md#L16963), [D285](../../spec/decisions/10-overloading.md#L746) | Дополнено | [RU](../../spec/modules.ru.md#L216) · [EN](../../spec/modules.md#L209) | Приоритет конкретного получателя, структурная применимость и конфликт методов. Алгоритм регистрации Oracle не задаёт норму. |
| [D358](../../spec/decisions/02-types.md#L17964), [D359](../../spec/decisions/02-types.md#L18018), [D364](../../spec/decisions/02-types.md#L17047) | Библиотека | [RU](../../spec/runtime.ru.md#L5) · [EN](../../spec/runtime.md#L5) | Модель HTTP, потребление Body и обёртки сетевых дескрипторов. Проверять обязательства владельца независимо от устройства сетевой библиотеки. |
| [D382](../../spec/decisions/02-types.md#L18166), [D435](../../spec/decisions/02-types.md#L18210), [D436](../../spec/decisions/02-types.md#L18321) | Пробел | [RU](../../spec/syntax.ru.md#L982) · [EN](../../spec/syntax.md#L940) | Описать атрибуты сериализации у объявления и поля, проверки имён и строгую обработку неизвестных полей по D436. |
| [D438](../../spec/decisions/02-types.md#L18393) | Проверить | [RU](../../spec/syntax.ru.md#L2115) · [EN](../../spec/syntax.md#L2053) | Отделить контракт Reflect и синтез описания структуры от конкретного API TypeShape. |
| [D417](../../spec/decisions/02-types.md#L18550) | Дополнено | [RU](../../spec/syntax.ru.md#L499) · [EN](../../spec/syntax.md#L480) | Явный и неявный возврат литерала замыкания при скалярном результате. |
| [D424](../../spec/decisions/02-types.md#L11388) | Дополнено | [RU](../../spec/runtime.ru.md#L362) · [EN](../../spec/runtime.md#L333) | Неявная небезопасность внешней функции, включая результат и вложенный указатель в кортеже или массиве фиксированной длины. |
| [D433](../../spec/decisions/02-types.md#L19557) | Дополнено | [RU](../../spec/conversions.ru.md#L25) · [EN](../../spec/conversions.md#L23) | Расширение типизированной ветви отменено D491. Контекст литерала задаёт D489. |
| [D498](../../spec/decisions/02-types.md#L21239) | Дополнено | [RU](../../spec/conversions.ru.md#L32) · [EN](../../spec/conversions.md#L26) | Раздельные округления и явная fma по поправке от 29 ноября. Требование к битам не доказывается одним запуском. |
| [D1](../../spec/decisions/01-philosophy.md#L15), [D10](../../spec/decisions/01-philosophy.md#L187) | Контекст | — | Принципы проектирования. Конкретные правила протоколов и эффектов проверяются в профильных решениях. |
| [D460](../../spec/decisions/01-philosophy.md#L312) | Контекст | — | Границы заморозки тега и порядок версионирования. |
| [D20](../../spec/decisions/03-syntax.md#L255) | Частично | [RU](../../spec/syntax.ru.md#L476) · [EN](../../spec/syntax.md#L457) | Единичный результат и стрелка изложены по D45. Сверить остальные позиции функционального типа. |
| [D59](../../spec/decisions/03-syntax.md#L4665), [D411](../../spec/decisions/03-syntax.md#L12673) | Частично | [RU](../../spec/syntax.ru.md#L1224) · [EN](../../spec/syntax.md#L1177) | Пропуск частей образца и разбор записи сверены с D486. Проверка остатка массива отдельно не закрыта. |
| [D126](../../spec/decisions/03-syntax.md#L6929), [D160](../../spec/decisions/03-syntax.md#L7790), [D190](../../spec/decisions/03-syntax.md#L10334) | Снято | — | Простая форма external type и старые формы очистки сняты. D190 перечисляет отвергнутые альтернативы. |
| [D227](../../spec/decisions/03-syntax.md#L11208) | Частично | [RU](../../spec/syntax.ru.md#L284) · [EN](../../spec/syntax.md#L271) | Тип числового литерала и контекст сверять с D489 и D499. |
| [D2](../../spec/decisions/04-effects.md#L38), [D3](../../spec/decisions/04-effects.md#L191), [D11](../../spec/decisions/04-effects.md#L396), [D18](../../spec/decisions/04-effects.md#L686) | Частично | [RU](../../spec/effects.ru.md#L5) · [EN](../../spec/effects.md#L5) | Исторические формы имён и операций читать с D459. Проверить действующий синтаксис строки эффектов и установки обработчика. |
| [D4](../../spec/decisions/04-effects.md#L290), [D67](../../spec/decisions/04-effects.md#L4393) | Снято | [RU](../../spec/effects.ru.md#L433) · [EN](../../spec/effects.md#L425) | Операторы распространения ошибки рассматриваются по D85. |
| [D64](../../spec/decisions/04-effects.md#L4159) | Снято | [RU](../../spec/effects.ru.md#L254) · [EN](../../spec/effects.md#L252) | Блочные формы сняты. Отдельно действуют аннотации контекста вызова. |
| [D118](../../spec/decisions/04-effects.md#L5861) | Проверить | [RU](../../spec/effects.ru.md#L408) · [EN](../../spec/effects.md#L400) | Сохранение типизированной нагрузки при передаче Fail через обработчик. |
| [D295](../../spec/decisions/04-effects.md#L6442), [D301](../../spec/decisions/04-effects.md#L6614), [D302](../../spec/decisions/04-effects.md#L6715), [D377](../../spec/decisions/04-effects.md#L6543), [D407](../../spec/decisions/04-effects.md#L6828), [D173](../../spec/decisions/08-runtime.md#L4169), [D505](../../spec/decisions/08-runtime.md#L9805) | Библиотека | [RU](../../spec/effects.ru.md#L112) · [EN](../../spec/effects.md#L111) | DNS, TCP и UDP, разделение потока и сроки подключения. Старые названия сопоставить с переработкой D407. |
| [D316](../../spec/decisions/04-effects.md#L7019), [D317](../../spec/decisions/04-effects.md#L7094), [D318](../../spec/decisions/04-effects.md#L7160), [D319](../../spec/decisions/04-effects.md#L7175), [D320](../../spec/decisions/04-effects.md#L7195), [D321](../../spec/decisions/04-effects.md#L7213), [D124](../../spec/decisions/06-concurrency.md#L3884) | Библиотека | [RU](../../spec/concurrency.ru.md#L61) · [EN](../../spec/concurrency.md#L59) | Источники времени, длительность и абсолютный срок. Правила календаря, переполнения и неоднозначного местного времени относятся к API времени. |
| [D322](../../spec/decisions/04-effects.md#L7255), [D323](../../spec/decisions/04-effects.md#L7336), [D324](../../spec/decisions/04-effects.md#L7470) | Библиотека | [RU](../../spec/effects.ru.md#L112) · [EN](../../spec/effects.md#L111) | Разделение Io, Fs и Os. Сверить видимые эффекты операций и владение File, не дублировать все функции. |
| [D333](../../spec/decisions/04-effects.md#L7767), [D334](../../spec/decisions/04-effects.md#L7819), [D335](../../spec/decisions/04-effects.md#L7847), [D336](../../spec/decisions/04-effects.md#L7891), [D337](../../spec/decisions/04-effects.md#L7918) | Библиотека | [RU](../../spec/effects.ru.md#L112) · [EN](../../spec/effects.md#L111) | Чистые кодеки, предел распаковки, потоки, контрольные суммы и интеграция brotli. |
| [D357](../../spec/decisions/04-effects.md#L7743), [D360](../../spec/decisions/04-effects.md#L7756), [D454](../../spec/decisions/04-effects.md#L8541) | Библиотека | [RU](../../spec/effects.ru.md#L275) · [EN](../../spec/effects.md#L272) | Транспорт и политика HTTP, источник случайности и обработчики по умолчанию. |
| [D423](../../spec/decisions/04-effects.md#L7953), [D427](../../spec/decisions/04-effects.md#L7998) | Проверить | [RU](../../spec/conversions.ru.md#L5) · [EN](../../spec/conversions.md#L5) | Сверить отказ при переполнении, делении, остатке и отрицании с режимами сборки. |
| [D21](../../spec/decisions/05-memory.md#L250) | Снято | — | Опциональный сбор циклов отменён. |
| [D97](../../spec/decisions/06-concurrency.md#L3442), [D98](../../spec/decisions/06-concurrency.md#L3646), [D103](../../spec/decisions/06-concurrency.md#L3804), [D243](../../spec/decisions/06-concurrency.md#L6780), [D244](../../spec/decisions/06-concurrency.md#L6848), [D245](../../spec/decisions/06-concurrency.md#L6906), [D270](../../spec/decisions/06-concurrency.md#L6947), [D271](../../spec/decisions/06-concurrency.md#L6989), [D273](../../spec/decisions/06-concurrency.md#L7038), [D466](../../spec/decisions/06-concurrency.md#L6451) | Механизм | [RU](../../spec/concurrency.ru.md#L582) · [EN](../../spec/concurrency.md#L558) | Размещение стека, очередь, пробуждение, точки вытеснения, анализ GC и драйвер ввода-вывода. Наблюдаемые правила ожидания проверять отдельно. |
| [D137](../../spec/decisions/06-concurrency.md#L4140), [D138](../../spec/decisions/06-concurrency.md#L4195), [D451](../../spec/decisions/06-concurrency.md#L4359) | Частично | [RU](../../spec/concurrency.ru.md#L563) · [EN](../../spec/concurrency.md#L540) | Сопоставить параметры пула с поздним решением D451 о создании рабочих потоков. |
| [D370](../../spec/decisions/06-concurrency.md#L5941) | Контекст | [RU](../../spec/concurrency.ru.md#L417) · [EN](../../spec/concurrency.md#L405) | Рекомендации по выбору примитива. Договор каждого примитива задан отдельными решениями. |
| [D100](../../spec/decisions/07-modules.md#L2281) | Частично | [RU](../../spec/modules.ru.md#L5) · [EN](../../spec/modules.md#L5) | Выбор прелюдии описан в разделе разрешения имён. Проверить остальные правила файла конфигурации модуля. |
| [D134](../../spec/decisions/07-modules.md#L2699), [D292](../../spec/decisions/07-modules.md#L916), [D293](../../spec/decisions/07-modules.md#L949), [D381](../../spec/decisions/08-runtime.md#L8982) | Механизм | [RU](../../spec/modules.ru.md#L272) · [EN](../../spec/modules.md#L263) | Внутренние имена символов и сбор сигнатур. Гарантии разрешения имён не зависят от структуры таблиц. |
| [D139](../../spec/decisions/07-modules.md#L2826), [D140](../../spec/decisions/07-modules.md#L2881) | Проверить | [RU](../../spec/modules.ru.md#L221) · [EN](../../spec/modules.md#L214) | Проверить диапазоны версий, поверхность эффектов и запреты на границе зависимости. |
| [D7](../../spec/decisions/08-runtime.md#L28), [D274](../../spec/decisions/08-runtime.md#L8411) | Контекст | — | Режимы разработки и доступность интерпретатора относятся к руководству CLI. Не выдавать старую модель запуска за действующую. |
| [D41](../../spec/decisions/08-runtime.md#L1634) | Частично | [RU](../../spec/modules.ru.md#L145) · [EN](../../spec/modules.md#L139) | Статические функции сопоставить с правилами модульных значений D184. |
| [D70](../../spec/decisions/08-runtime.md#L1787) | Снято | [RU](../../spec/conversions.ru.md#L165) · [EN](../../spec/conversions.md#L156) | Старый ToStr заменён D73. |
| [D76](../../spec/decisions/08-runtime.md#L2866), [D141](../../spec/decisions/08-runtime.md#L3918), [D179](../../spec/decisions/08-runtime.md#L4655) | Библиотека | [RU](../../spec/runtime.ru.md#L5) · [EN](../../spec/runtime.md#L5) | Наблюдение памяти, операции доступа и владение StringBuilder. |
| [D81](../../spec/decisions/08-runtime.md#L2991) | Проверить | [RU](../../spec/runtime.ru.md#L200) · [EN](../../spec/runtime.md#L193) | Развести обычный assert и debug_assert в режимах сборки. |
| [D82](../../spec/decisions/08-runtime.md#L3159) | Частично | [RU](../../spec/runtime.ru.md#L330) · [EN](../../spec/runtime.md#L321) | Старую внешнюю форму сопоставить с двумя ABI D282. |
| [D217](../../spec/decisions/08-runtime.md#L4945), [D219](../../spec/decisions/08-runtime.md#L5331), [D223](../../spec/decisions/08-runtime.md#L6132), [D247](../../spec/decisions/08-runtime.md#L8047), [D275](../../spec/decisions/08-runtime.md#L8440), [D276](../../spec/decisions/08-runtime.md#L8320), [D279](../../spec/decisions/08-runtime.md#L8375), [D375](../../spec/decisions/08-runtime.md#L8532) | Механизм | [RU](../../spec/modules.ru.md#L272) · [EN](../../spec/modules.md#L263) | Кэширование, межпроцедурный анализ, переносимость и детерминизм C, миграция методов строк, GC. Отдельно сохранять наблюдаемую семантику выражений. |
| [D233](../../spec/decisions/08-runtime.md#L8189) | Проверить | [RU](../../spec/concurrency.ru.md#L563) · [EN](../../spec/concurrency.md#L540) | Настройка арены файберов в окружении и манифесте. |
| [D294](../../spec/decisions/08-runtime.md#L8861), [D418](../../spec/decisions/08-runtime.md#L8903) | Дополнено | [RU](../../spec/runtime.ru.md#L365) · [EN](../../spec/runtime.md#L356) | Пара указателя и длины, копирование и усечение при преобразовании в CStr. Написание метода в D294 и релизе различается. |
| [D366](../../spec/decisions/08-runtime.md#L3757) | Проверить | [RU](../../spec/modules.ru.md#L66) · [EN](../../spec/modules.md#L62) | Проверить выбор прелюдии по редакции языка. |
| [D95](../../spec/decisions/09-tooling.md#L796), [D107](../../spec/decisions/09-tooling.md#L1532), [D114](../../spec/decisions/09-tooling.md#L2018), [D116](../../spec/decisions/09-tooling.md#L2070), [D127](../../spec/decisions/09-tooling.md#L2278), [D165](../../spec/decisions/09-tooling.md#L2351), [D166](../../spec/decisions/09-tooling.md#L2433), [D278](../../spec/decisions/09-tooling.md#L2984), [D283](../../spec/decisions/09-tooling.md#L3039), [D296](../../spec/decisions/09-tooling.md#L3129), [D297](../../spec/decisions/09-tooling.md#L3278), [D298](../../spec/decisions/09-tooling.md#L2912), [D303](../../spec/decisions/09-tooling.md#L3343), [D376](../../spec/decisions/09-tooling.md#L2791), [D378](../../spec/decisions/09-tooling.md#L3505), [D379](../../spec/decisions/09-tooling.md#L3561), [D380](../../spec/decisions/09-tooling.md#L3618) | Инструменты | — | CLI, JSON документации, проверяющий движок, миграция, бюджет тестов, редактор и LSP. Отдельно оценить видимые последствия удаления недостижимого кода D283. |
| [D96](../../spec/decisions/09-tooling.md#L957), [D105](../../spec/decisions/09-tooling.md#L1113), [D106](../../spec/decisions/09-tooling.md#L1339), [D428](../../spec/decisions/09-tooling.md#L4029) | Проверить | [RU](../../spec/syntax.ru.md#L902) · [EN](../../spec/syntax.md#L867) | Грамматика атрибутов, документационные тесты и подавление предупреждений. |
| [D121](../../spec/decisions/09-tooling.md#L2131) | Проверить | [RU](../../spec/syntax.ru.md#L2442) · [EN](../../spec/syntax.md#L2367) | Синтаксис bench и контекст measure отделить от запуска измерений. |
| [D257](../../spec/decisions/09-tooling.md#L2632), [D272](../../spec/decisions/09-tooling.md#L2734) | Механизм | [RU](../../spec/syntax.ru.md#L1922) · [EN](../../spec/syntax.md#L1859) | Оптимизация доказанных проверок. Не ослаблять предусловия индексирования и контрактов. |
| [D263](../../spec/decisions/10-overloading.md#L667) | Библиотека | [RU](../../spec/syntax.ru.md#L557) · [EN](../../spec/syntax.md#L538) | Операции перестройки Vec и их связь с оператором сложения. |
| [D269](../../spec/decisions/10-overloading.md#L600) | Библиотека | [RU](../../spec/conversions.ru.md#L165) · [EN](../../spec/conversions.md#L156) | Реализации Display и Debug для примитивов. |

## Проверки Oracle 0.1.18

Использованы [релиз Linux x86_64](296-runtime-coverage.md#волна-48-релиз-oracle-0118),
исходники и тесты `24f0ed6d3`. Каждый файл проверяется отдельно командой
`nova test FILE --jobs 2 --full --toolchain clang` при `NOVA_MULTI_TU=1`.
В каталоге сеанса `scratch-opencode/296/check018` находятся список
`list53`, сводка `run53log` и отдельные журналы `53-*.log`.

Все 12 файлов дали по одному PASS, в том числе отрицательные проверки
с ожидаемой диагностикой. Названия ниже приведены без расширения `.nv`.

| Решения | Файлы | Предел вывода |
|---|---|---|
| D109, D119 | `d109_f64_pow_wrong_arg_type_neg`, `d119_method_level_type_params` | Неверный аргумент pow и параметры метода. Остальные методы не проверялись. |
| D224 | `d224_priv_escape_hatches` | Чтение и создание по разрешению функции, чтение поля методом указанного типа. Не доказан отказ для постороннего типа. |
| D294 | `d294_str_as_ptr` | Используется метод ptr. Имя файла сохранило прежнее написание. |
| D355, D285 | `blanket_conflict_neg`, `d712_blanket_user_type_pos` | Проверены конфликт и вызов на пользовательском типе. Не все варианты конкуренции методов. |
| D417 | `d417_closure_scalar_return_neg` | Отказ для литерала замыкания при скалярном результате. |
| D424 | `d424_rawptr_unsafe_pos`, `d424_rawptr_extern_unwrapped_neg` | Вызов с обёрткой и отказ без неё. Вложенные типы сверены по fn_sig_has_raw_ptr. |
| D433 | `n_match_arm_width_mismatch`, `p1608_match_arms_f32_f64_neg` | Несовместимые типы ветвей. |
| D498 | `std/src/math/fma_test` | Битовые результаты явной операции в режиме Dev на Linux с Clang. Сравнение режимов и платформ не выполнялось. |

D182 и обе формы преобразования D418 сверены по тексту решений.
Для D418 дополнительно проверен исходный код `std/src/ffi/cstr.nv`.
По [D498](../../spec/decisions/02-types.md#L21242) для f32 также
предусмотрена функция `fma`. В [библиотеке релиза](https://github.com/nv-lang/nova/blob/24f0ed6d3bc88a801b9f497b14ef4a74513f265a/std/src/math/fma.nv#L25)
объявлена `export fn fma32(a f32, b f32, c f32) -> f32`. Это граница
реализации из №2078. Расхождение в D294 описано в
[плане](296-spec-consolidation.md#разбор-остатка-по-журналу-решений).
