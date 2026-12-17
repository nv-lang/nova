# План 296. Обратная сверка конкурентности

**Статус:** инвентаризация. Проверка всех условий и исключений открыта.

В [индексе](../../spec/decisions/INDEX-by-feature.md#concurrency) 35 строк.
В журнале конкурентности 50 заголовков решений. Обе редакции называют
одни и те же 44 номера. Объединение даёт 59 строк без повторов.
Текст журнала 06 совпадает с Oracle 0.1.17
(`4010542fe1c2bfb200e45002a720f641009c6d34`) после исключения служебной
разметки и адресов ссылок. Сравнение не распространяется на другие журналы.

Ссылки RU и EN ведут к упоминаниям в главе или к действующей замене.
Прочерк означает отсутствие прямого
адреса. Для механизмов реализации он сам по себе не доказывает пробел
языковой нормы. К ведёт к [карте](296-concurrency-coverage.md).
Строки 17–32 описывают входное состояние, не результат прогона.
Две вставки Nova совпадают в RU и EN и с рабочими фикстурами.
Файл `spec_channel_example.nv` совпадает с релизным,
`spec_fiber_park_example.nv` отсутствует в дереве тега.
Исполнение в этой сверке не повторялось.

## Границы проверки

- [Серия 0.1.17](296-concurrency-coverage.md#oracle-0117) касается отмены,
  передачи и обработчиков. Её 29 результатов не переносятся на остальные строки.
- [Ожидание процесса](296-concurrency-coverage.md#ожидание-процесса-и-структурная-отмена)
  охватывает срок и токен. Для токена проверен Child.wait. Привязка
  к D453 и D492 учитывает поправку D442.
- До приёмки нужны проверка справедливости очередей, ограничений
  стека и вытеснения, границы отмены сна и повторная сверка порядка
  очистки. В6 и В8 остаются на согласовании. D510 исключён из действующей нормы.

## Тематический индекс

| Источник | RU | EN | Карта | Предмет и граница проверки |
| --- | --- | --- | --- | --- |
| [D14](../../spec/decisions/06-concurrency.md#L33) | [334](../../spec/concurrency.ru.md#L334) | [325](../../spec/concurrency.md#L325) | [К17](296-concurrency-coverage.md#L17) | Приостановка файбера позволяет выполнять другие файберы. Гарантии планирования проверять отдельно. |
| [D50](../../spec/decisions/06-concurrency.md#L239) | [12](../../spec/concurrency.ru.md#L12), [19](../../spec/concurrency.ru.md#L19) | [11](../../spec/concurrency.md#L11), [18](../../spec/concurrency.md#L18) | [К17](296-concurrency-coverage.md#L17), [К18](296-concurrency-coverage.md#L18), [К32](296-concurrency-coverage.md#L32) | Запуск и отделение. Порядок выхода В8 остаётся открытым. |
| [D71](../../spec/decisions/06-concurrency.md#L755) | [287](../../spec/concurrency.ru.md#L287) | [280](../../spec/concurrency.md#L280) | [К17](296-concurrency-coverage.md#L17) | Начало цепочки поправок. Для исхода области читать D414. |
| [D75](../../spec/decisions/06-concurrency.md#L1228) | [33](../../spec/concurrency.ru.md#L33), [41](../../spec/concurrency.ru.md#L41), [48](../../spec/concurrency.ru.md#L48), [54](../../spec/concurrency.ru.md#L54), [70](../../spec/concurrency.ru.md#L70) | [31](../../spec/concurrency.md#L31), [40](../../spec/concurrency.md#L40), [47](../../spec/concurrency.md#L47), [52](../../spec/concurrency.md#L52), [67](../../spec/concurrency.md#L67) | [К19](296-concurrency-coverage.md#L19) | Токен, очистка и исход с учётом D408, D442 и D455. |
| [D79](../../spec/decisions/06-concurrency.md#L1490) | [359](../../spec/concurrency.ru.md#L359), [374](../../spec/concurrency.ru.md#L374) | [349](../../spec/concurrency.md#L349), [364](../../spec/concurrency.md#L364) | [К24](296-concurrency-coverage.md#L24) | Семейства каналов с учётом D91 и D94. D510 не применять. |
| [D80](../../spec/decisions/06-concurrency.md#L1859) | [179](../../spec/concurrency.ru.md#L179) | [172](../../spec/concurrency.md#L172) | [К22](296-concurrency-coverage.md#L22) | Область действия обработчика при запуске. |
| [D91](../../spec/decisions/06-concurrency.md#L2212) | [359](../../spec/concurrency.ru.md#L359) | [349](../../spec/concurrency.md#L349) | [К24](296-concurrency-coverage.md#L24) | Каналы и закрытие. Черновик D510 норму не меняет. |
| [D92](../../spec/decisions/06-concurrency.md#L2912) | [9](../../spec/concurrency.ru.md#L9) | [9](../../spec/concurrency.md#L9) | [К17](296-concurrency-coverage.md#L17), [К32](296-concurrency-coverage.md#L32) | Завершение main. Расхождение В8 не разрешено. |
| [D93](../../spec/decisions/06-concurrency.md#L2642) | [638](../../spec/concurrency.ru.md#L638) | [613](../../spec/concurrency.md#L613) | [К26](296-concurrency-coverage.md#L26), [К29](296-concurrency-coverage.md#L29) | Публичный контракт парковки. Общий арбитраж В6 открыт. |
| [D94](../../spec/decisions/06-concurrency.md#L3195) | [368](../../spec/concurrency.ru.md#L368), [374](../../spec/concurrency.ru.md#L374), [383](../../spec/concurrency.ru.md#L383) | [358](../../spec/concurrency.md#L358), [364](../../spec/concurrency.md#L364), [371](../../spec/concurrency.md#L371) | [К24](296-concurrency-coverage.md#L24), [К25](296-concurrency-coverage.md#L25) | Выбор ветви и закрытие канала. Не обобщать проверку одного семейства. |
| [D136](../../spec/decisions/06-concurrency.md#L4079) | [600](../../spec/concurrency.ru.md#L600) | [574](../../spec/concurrency.md#L574) | [К31](296-concurrency-coverage.md#L31), [К32](296-concurrency-coverage.md#L32) | Предел воркеров и наблюдаемое количество по D502. |
| [D167](../../spec/decisions/06-concurrency.md#L4480) | [553](../../spec/concurrency.ru.md#L553) | [530](../../spec/concurrency.md#L530) | [К27](296-concurrency-coverage.md#L27) | Порядок памяти. Матрица операций открыта. |
| [D168](../../spec/decisions/06-concurrency.md#L4557) | [553](../../spec/concurrency.ru.md#L553) | [530](../../spec/concurrency.md#L530) | [К27](296-concurrency-coverage.md#L27) | Размеры атомиков с учётом D425 и D426. |
| [D169](../../spec/decisions/06-concurrency.md#L5127) | [452](../../spec/concurrency.ru.md#L452) | [437](../../spec/concurrency.md#L437) | [К28](296-concurrency-coverage.md#L28), [К131](296-concurrency-coverage.md#L131) | Блокировки. Не проверены все сочетания ожидания и справедливости. |
| [D170](../../spec/decisions/06-concurrency.md#L5405) | [499](../../spec/concurrency.ru.md#L499) | [478](../../spec/concurrency.md#L478) | [К28](296-concurrency-coverage.md#L28), [К29](296-concurrency-coverage.md#L29), [К132](296-concurrency-coverage.md#L132) | Координация. Для повторного захвата ReentrantMutex остаётся проверить глубину. |
| [D171](../../spec/decisions/06-concurrency.md#L4837) | [524](../../spec/concurrency.ru.md#L524) | [501](../../spec/concurrency.md#L501) | [К28](296-concurrency-coverage.md#L28), [К133](296-concurrency-coverage.md#L133) | Однократная инициализация. Проверка одного исхода не покрывает отмену. |
| [D174](../../spec/decisions/06-concurrency.md#L6256) | [452](../../spec/concurrency.ru.md#L452) | [437](../../spec/concurrency.md#L437) | [К28](296-concurrency-coverage.md#L28), [К135](296-concurrency-coverage.md#L135) | Охраны, разрешения и завершение инициализации. Условия автоматической очистки см. в рантайме. |
| [D188](../../spec/decisions/03-syntax.md#L9500) | [41](../../spec/concurrency.ru.md#L41), [136](../../spec/concurrency.ru.md#L136), [212](../../spec/concurrency.ru.md#L212), [307](../../spec/concurrency.ru.md#L307) | [40](../../spec/concurrency.md#L40), [131](../../spec/concurrency.md#L131), [206](../../spec/concurrency.md#L206), [298](../../spec/concurrency.md#L298) | [К20](296-concurrency-coverage.md#L20) | Очистка ресурсов на выходе из области. |
| [D408](../../spec/decisions/06-concurrency.md#L7116) | [70](../../spec/concurrency.ru.md#L70), [75](../../spec/concurrency.ru.md#L75), [82](../../spec/concurrency.ru.md#L82), [96](../../spec/concurrency.ru.md#L96) | [67](../../spec/concurrency.md#L67), [72](../../spec/concurrency.md#L72), [79](../../spec/concurrency.md#L79), [92](../../spec/concurrency.md#L92) | [К19](296-concurrency-coverage.md#L19) | Срок, наследование и поздняя регистрация ожидания. |
| [D414](../../spec/decisions/06-concurrency.md#L7288) | [26](../../spec/concurrency.ru.md#L26), [76](../../spec/concurrency.ru.md#L76), [287](../../spec/concurrency.ru.md#L287), [298](../../spec/concurrency.ru.md#L298), [308](../../spec/concurrency.ru.md#L308), [331](../../spec/concurrency.ru.md#L331), [374](../../spec/concurrency.ru.md#L374), [383](../../spec/concurrency.ru.md#L383) | [25](../../spec/concurrency.md#L25), [73](../../spec/concurrency.md#L73), [280](../../spec/concurrency.md#L280), [290](../../spec/concurrency.md#L290), [299](../../spec/concurrency.md#L299), [322](../../spec/concurrency.md#L322), [364](../../spec/concurrency.md#L364), [371](../../spec/concurrency.md#L371) | [К18](296-concurrency-coverage.md#L18), [К21](296-concurrency-coverage.md#L21), [К24](296-concurrency-coverage.md#L24), [К98](296-concurrency-coverage.md#L98) | Эскалация, хвост до join и правила каналов. Отмена токеном после хвоста открыта. |
| [D415](../../spec/decisions/06-concurrency.md#L7567) | [157](../../spec/concurrency.ru.md#L157), [170](../../spec/concurrency.ru.md#L170), [210](../../spec/concurrency.ru.md#L210) | [152](../../spec/concurrency.md#L152), [164](../../spec/concurrency.md#L164), [204](../../spec/concurrency.md#L204) | [К23](296-concurrency-coverage.md#L23) | Захваты и передача владения. См. также D441 и D446. |
| [D425](../../spec/decisions/06-concurrency.md#L8149) | [561](../../spec/concurrency.ru.md#L561) | [538](../../spec/concurrency.md#L538) | [К27](296-concurrency-coverage.md#L27) | Результат CAS. Отдельно учитывать D426. |
| [D426](../../spec/decisions/06-concurrency.md#L8287) | [561](../../spec/concurrency.ru.md#L561) | [538](../../spec/concurrency.md#L538) | [К27](296-concurrency-coverage.md#L27) | Ограничения атомарных операций. |
| [D439](../../spec/decisions/06-concurrency.md#L8422) | [95](../../spec/concurrency.ru.md#L95) | [91](../../spec/concurrency.md#L91) | [К20](296-concurrency-coverage.md#L20) | Прямое ожидание в теле области без spawn. При структурной отмене применять D442 и D501. |
| [D441](../../spec/decisions/06-concurrency.md#L9270) | [170](../../spec/concurrency.ru.md#L170), [179](../../spec/concurrency.ru.md#L179) | [164](../../spec/concurrency.md#L164), [172](../../spec/concurrency.md#L172) | [К23](296-concurrency-coverage.md#L23), [К98](296-concurrency-coverage.md#L98) | Наследование обработчика и граница файбера. |
| [D442](../../spec/decisions/06-concurrency.md#L8634) | [48](../../spec/concurrency.ru.md#L48), [95](../../spec/concurrency.ru.md#L95), [96](../../spec/concurrency.ru.md#L96), [105](../../spec/concurrency.ru.md#L105), [121](../../spec/concurrency.ru.md#L121), [126](../../spec/concurrency.ru.md#L126), [134](../../spec/concurrency.ru.md#L134) | [47](../../spec/concurrency.md#L47), [91](../../spec/concurrency.md#L91), [92](../../spec/concurrency.md#L92), [101](../../spec/concurrency.md#L101), [117](../../spec/concurrency.md#L117), [121](../../spec/concurrency.md#L121), [129](../../spec/concurrency.md#L129) | [К20](296-concurrency-coverage.md#L20), [К29](296-concurrency-coverage.md#L29), [К97](296-concurrency-coverage.md#L97), [К112](296-concurrency-coverage.md#L112) | Отмена ожидания. Находка 69, №2361. Обычный Interrupted не доказывает отмену. |
| [D446](../../spec/decisions/06-concurrency.md#L8927) | [157](../../spec/concurrency.ru.md#L157), [162](../../spec/concurrency.ru.md#L162), [198](../../spec/concurrency.ru.md#L198), [279](../../spec/concurrency.ru.md#L279) | [152](../../spec/concurrency.md#L152), [157](../../spec/concurrency.md#L157), [191](../../spec/concurrency.md#L191), [272](../../spec/concurrency.md#L272) | [К23](296-concurrency-coverage.md#L23) | Конкретная блокировка, срок жизни представления и независимая копия. |
| [D449](../../spec/decisions/06-concurrency.md#L7216) | [82](../../spec/concurrency.ru.md#L82), [89](../../spec/concurrency.ru.md#L89) | [79](../../spec/concurrency.md#L79), [85](../../spec/concurrency.md#L85) | [К19](296-concurrency-coverage.md#L19) | Обработчик срока и результат области. |
| [D455](../../spec/decisions/06-concurrency.md#L9702) | [54](../../spec/concurrency.ru.md#L54), [59](../../spec/concurrency.ru.md#L59), [77](../../spec/concurrency.ru.md#L77), [89](../../spec/concurrency.ru.md#L89) | [52](../../spec/concurrency.md#L52), [57](../../spec/concurrency.md#L57), [74](../../spec/concurrency.md#L74), [85](../../spec/concurrency.md#L85) | [К19](296-concurrency-coverage.md#L19) | Сочетание токена и срока, тип исхода. |
| [D493](../../spec/decisions/04-effects.md#L9187) | [157](../../spec/concurrency.ru.md#L157) | [152](../../spec/concurrency.md#L152) | [К23](296-concurrency-coverage.md#L23) | Обязательный запрет маркерных эффектов на границе файбера. |
| [D501](../../spec/decisions/06-concurrency.md#L9822) | [105](../../spec/concurrency.ru.md#L105), [135](../../spec/concurrency.ru.md#L135) | [101](../../spec/concurrency.md#L101), [130](../../spec/concurrency.md#L130) | [К20](296-concurrency-coverage.md#L20), [К29](296-concurrency-coverage.md#L29), [К97](296-concurrency-coverage.md#L97) | Доставка отмены в том числе через вспомогательную функцию. |
| [D502](../../spec/decisions/06-concurrency.md#L9918) | [600](../../spec/concurrency.ru.md#L600) | [574](../../spec/concurrency.md#L574) | [К31](296-concurrency-coverage.md#L31) | Пределы двух пулов и рост по спросу. Находка 25 относится к версии своей пробы. |
| [D503](../../spec/decisions/06-concurrency.md#L9998) | [210](../../spec/concurrency.ru.md#L210) | [204](../../spec/concurrency.md#L204) | [К23](296-concurrency-coverage.md#L23) | Передача при запуске и проверка применимости consume. |
| [D508](../../spec/decisions/06-concurrency.md#L8895) | [358](../../spec/concurrency.ru.md#L358) | [349](../../spec/concurrency.md#L349) | [К24](296-concurrency-coverage.md#L24), [К29](296-concurrency-coverage.md#L29), [К97](296-concurrency-coverage.md#L97) | Приоритет завершённой передачи ограничен каналами. Не решает общий В6. |
| [D510](../../spec/decisions/06-concurrency.md#L10060) | [393](../../spec/concurrency.ru.md#L393) | [381](../../spec/concurrency.md#L381) | [К25](296-concurrency-coverage.md#L25) | Черновик. Упоминание в главе не означает вступление в силу. |

## Другие решения журнала 06

| Источник | RU | EN | Карта | Предмет и граница проверки |
| --- | --- | --- | --- | --- |
| [D97](../../spec/decisions/06-concurrency.md#L3442) | — | — | [К30](296-concurrency-coverage.md#L30) | Устройство стека. Проверить отдельно публичные пределы и настройки. |
| [D98](../../spec/decisions/06-concurrency.md#L3646) | — | — | [К30](296-concurrency-coverage.md#L30) | Механизм рантайма. Локальность цикла libuv не предписывает синтаксис. |
| [D103](../../spec/decisions/06-concurrency.md#L3804) | — | — | [К30](296-concurrency-coverage.md#L30) | Вытеснение. Нужна граница между наблюдаемой гарантией и механизмом. |
| [D124](../../spec/decisions/06-concurrency.md#L3884) | [63](../../spec/concurrency.ru.md#L63) | [61](../../spec/concurrency.md#L61) | [К19](296-concurrency-coverage.md#L19) | Частично. Тип абсолютного срока. Замена Monotonic на Timestamp не проверена. |
| [D137](../../spec/decisions/06-concurrency.md#L4140) | [586](../../spec/concurrency.ru.md#L586) | [561](../../spec/concurrency.md#L561) | [К31](296-concurrency-coverage.md#L31) | Параметр init. Материализацию уточняют D451 и D502. |
| [D138](../../spec/decisions/06-concurrency.md#L4195) | [594](../../spec/concurrency.ru.md#L594) | [569](../../spec/concurrency.md#L569) | [К31](296-concurrency-coverage.md#L31) | Рост по спросу по D502. Отдельно проверить режим M:N по умолчанию. |
| [D172](../../spec/decisions/06-concurrency.md#L5637) | [537](../../spec/concurrency.ru.md#L537), [545](../../spec/concurrency.ru.md#L545) | [514](../../spec/concurrency.md#L514), [522](../../spec/concurrency.md#L522) | [К22](296-concurrency-coverage.md#L22), [К30](296-concurrency-coverage.md#L30), [К134](296-concurrency-coverage.md#L134) | Классы вызовов #blocking и #realtime. Предупреждения проверены по исходникам. |
| [D243](../../spec/decisions/06-concurrency.md#L6780) | — | — | [К26](296-concurrency-coverage.md#L26) | Хранилище очереди рантайма. Не выводить из него порядок исполнения. |
| [D244](../../spec/decisions/06-concurrency.md#L6848) | — | — | [К26](296-concurrency-coverage.md#L26) | Внутренний порядок парковки. Публичный контракт см. D93. |
| [D245](../../spec/decisions/06-concurrency.md#L6906) | — | — | [К26](296-concurrency-coverage.md#L26) | Механизм пробуждения воркера. Отличать от публичного токена. |
| [D270](../../spec/decisions/06-concurrency.md#L6947) | — | — | [К30](296-concurrency-coverage.md#L30) | Оптимизация циклов. Не обещать точку вытеснения на каждой итерации. |
| [D271](../../spec/decisions/06-concurrency.md#L6989) | — | — | [К30](296-concurrency-coverage.md#L30) | Оптимизация входа в функцию. Не устанавливает синтаксис вызова. |
| [D273](../../spec/decisions/06-concurrency.md#L7038) | — | — | [К30](296-concurrency-coverage.md#L30) | Анализ сборщика мусора. Не переносить как эффект в сигнатуре пользователя. |
| [D370](../../spec/decisions/06-concurrency.md#L5941) | — | — | [К28](296-concurrency-coverage.md#L28), [К140](296-concurrency-coverage.md#L140) | Руководство по выбору примитива. Не вводит обязательный порядок выбора. |
| [D416](../../spec/decisions/06-concurrency.md#L8021) | [331](../../spec/concurrency.ru.md#L331) | [322](../../spec/concurrency.md#L322) | [К21](296-concurrency-coverage.md#L21) | Завершение под надзором. Сопоставить с порядком D414. |
| [D451](../../spec/decisions/06-concurrency.md#L4359) | [594](../../spec/concurrency.ru.md#L594) | [569](../../spec/concurrency.md#L569) | [К31](296-concurrency-coverage.md#L31) | Полная материализация при старте заменена ростом по спросу D502. |
| [D466](../../spec/decisions/06-concurrency.md#L6451) | — | — | [К26](296-concurrency-coverage.md#L26) | Драйвер ввода-вывода. Отдельно сверить наблюдаемую отмену сна. |

## Смежные решения

| Источник | RU | EN | Карта | Предмет и граница проверки |
| --- | --- | --- | --- | --- |
| [D32](../../spec/decisions/02-types.md#L3329) | [269](../../spec/concurrency.ru.md#L269) | [263](../../spec/concurrency.md#L263) | [К23](296-concurrency-coverage.md#L23) | Копия значения не доказывает независимость изменяемого графа. |
| [D62](../../spec/decisions/04-effects.md#L2617) | [19](../../spec/concurrency.ru.md#L19) | [18](../../spec/concurrency.md#L18) | [К17](296-concurrency-coverage.md#L17), [К22](296-concurrency-coverage.md#L22) | Эффект Detach и его граница. |
| [D230](../../spec/decisions/02-types.md#L15533) | [273](../../spec/concurrency.ru.md#L273) | [266](../../spec/concurrency.md#L266) | [К23](296-concurrency-coverage.md#L23) | Независимость clone по контракту. Связь со скрытыми ссылками проверять отдельно. |
| [D314](../../spec/decisions/03-syntax.md#L12455) | [212](../../spec/concurrency.ru.md#L212) | [206](../../spec/concurrency.md#L206) | [К20](296-concurrency-coverage.md#L20) | Очистка при выходе, включая отмену. |
| [D447](../../spec/decisions/02-types.md#L19665) | [639](../../spec/concurrency.ru.md#L639) | [614](../../spec/concurrency.md#L614) | [К27](296-concurrency-coverage.md#L27) | Ограничение копирования атомиков. |
| [D453](../../spec/decisions/04-effects.md#L7546) | [125](../../spec/concurrency.ru.md#L125) | [120](../../spec/concurrency.md#L120) | [К112](296-concurrency-coverage.md#L112) | Только структурно прерванное ожидание по D442. См. №2361. |
| [D492](../../spec/decisions/04-effects.md#L8871) | [125](../../spec/concurrency.ru.md#L125) | [120](../../spec/concurrency.md#L120) | [К112](296-concurrency-coverage.md#L112) | Запуск процесса и ожидание по D442. Контроль раннего завершения см. №2361. |
| [D233](../../spec/decisions/08-runtime.md#L8189) | [565](../../spec/concurrency.ru.md#L565) | [542](../../spec/concurrency.md#L542) | [К200](296-concurrency-coverage.md#L200) | Волна 62. Размер стека и число мест на воркер. |
