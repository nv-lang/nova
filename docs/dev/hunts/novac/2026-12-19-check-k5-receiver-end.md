<!-- SPDX-License-Identifier: CC-BY-4.0 -->
КЛЕТКА | check | К5
КЛЕТКА | lower | К5

# Как Carina считает обязательство получателя при явном `consume @`

Охота на срезе `43b96324d` (Carina i96, `ae32ae7da`). Обе клетки читают одно требование из `spec/decisions/02-types.md` § «Обязательство получателя (№672, D432)»: перед `consume @` каждое consume-поле погашено или передано, обязательства вложенных ресурсов сохраняются, метод очистки гасит оболочку и остаётся должен поля. Класс К5 — правило записано прозой, а энфорс знает канонический путь. `check × К5` — повторная охота (предыдущая `2026-10-03-check-k5`): правило i96 живёт в этом модуле, и именно его канонические пути проверялись. `lower × К5` не охотилась ни разу.

## Происхождение компиляторов

Carina — родная, без Oracle. Цепочка восстановлена в `~/.bb-scratch/thr_385zkvxwpb/i100/CHAIN.md` (описание `CHAIN-i100.md`, SHA-256 `6aa37d36…a8a5d3`); каждый переход — публичный B1 emit → Clang, Oracle не запускался.

| ступень | что | SHA-256 |
| --- | --- | --- |
| i96 | ELF `i96-exe` — родная Карина исходников i96 (последняя ступень CHAIN) | `94466ecd598e00c106f33a0ccde6f86839e4d0c94aefd8ee01e001a5e89b337a` |
| B | `i96-exe emit novac/src/main.nv` над исходниками `43b96324d` → `before.c`, слинкован Clang → `before-exe` | C `126b3cec171b1f3126183f1fb1d782bceb7958700bbc60028409944286293d5a`, ELF `b33ed237dcf40a2db5cbdf8b8794e7b6b1b902eab4b83ea1eb4307c61ab22eb1` |
| C (повтор) | `before-exe emit novac/src/main.nv` над `git archive 43b96324d novac std` — C побайтно равен `before.c` (15424486 байта) | `126b3cec…2d5a` |

Исходники ступени B сверены с git: `novac/src` и `std/src` дерева, с которого эмитился `before.c`, побайтно равны `43b96324d` (`diff -rq`, 1356 файлов). Фиксированная точка C≡B проверена на этом дереве повторным emit (`nova-heavy-slot --targeted`). `before-exe` — единственная Карина, которой читаются пробы отчёта; копия `carina-native-43b96324d-exe` лежит рядом с поставкой.

Oracle того же дерева (`nova-cli/target/release/nova`, собран из `43b96324d`) — только неподвижная точка ПОВЕДЕНИЯ для дифференциала, как требует бриф охотника для трека novac; Carina им не собиралась. Карина, собранная Oracle (`nova build novac/src/main.nv`), в отчёте не засчитывается: все 31 проба и emit C прогнаны родной отдельно, выходы совпали с ней по строкам (31 из 31, `oraclebuilt-differential.txt` против `native-differential.txt` в поставке).

Carina запускалась с `NOVA_STD_PATH=<root>/std/src`, `NOVAC_SELF_PATH=<root>/novac/src`, `NOVA_TARGET_OS=linux`; `cmd.sh` каждой пробы ставит те же переменные.

## Находки

НАХОДКА | К5 | `novac/src/check/consume_shapes.nv:542` (`@flow_close_fields` считает листья) против `compiler-codegen/src/types/receiver_ownership.rs:88-99` (`check_nested` считает непосредственные поля) | nested-leaf-path | `sh docs/dev/hunts/novac/probes/2026-12-19-check-k5-receiver-end/nested-leaf-path/cmd.sh` | Oracle выходит с 1 (`p.nv:9 … возможно, потреблённой переменной @inner (D131)` и `[D133-not-consumed] transfer or consume field @inner`), Carina — с 0 без диагностик. По D133 «вложенная запись закрыта, когда каждый листовой путь Consumed» и по § «Обязательство получателя» «передача целого значения после частичного переноса недопустима» два места отвечают на один вопрос («закрыт ли `@inner`, у которого погашен только лист») по-разному. Какой из двух ответов верен, отчёт не решает.

НАХОДКА | К5 | `novac/src/check/consume_shapes.nv:486-500` (`@flow_field_use` отказывает любому обращению к пути с погашенным предком, включая цель присваивания) | rebind-then-drop | `sh docs/dev/hunts/novac/probes/2026-12-19-check-k5-receiver-end/rebind-then-drop/cmd.sh` | Oracle принимает (`ok: p.nv`), Carina выходит с 1: `p.nv:9 the field @.leaf is used after it was consumed (D131, D133)`. Строка 9 — присваивание `@leaf = leaf(2)` после `@leaf.drop()`; новое значение затем погашается строкой 10. Шаблон reopen для consume-метода спека не запрещает: фикстура `spec_tests/conformance/consume_ok_reopen.nv` держит его для `mut`-метода, а правило D133 «Assign in a Live consume field» различия режимов не делает. Энфорс знает путь «поле ушло — поле больше не пишется» и не знает путь «поле ушло — поле переписано — новое значение погашено». Возраст: та же строка и тот же код на родной базе `d8d93eeb6` (`d8-exe`) — старше i96.

НАХОДКА | К5 | `novac/src/check/consume_receiver.nv:26,31` (`recv_required` ложен для метода очистки, `@flow_check_receiver_exit` выходит сразу); проверка `@receiver_has_owned_payload` стоит только в `@flow_end_receiver` (строка 45) | cleanup-sum-payload | `sh docs/dev/hunts/novac/probes/2026-12-19-check-k5-receiver-end/cleanup-sum-payload/cmd.sh` | Oracle выходит с 1: `p.nv:7 [D133-not-consumed] transfer the sum or unpack its resource payload with match consume @`; Carina — с 0 без диагностик. Метод `Sum consume @cleanup` с пустым телом не разбирает сумму, у которой вариант несёт `Leaf consume`. На выходе Carina проверяет только поля (`@flow_close_fields`), а у суммы их нет. В Oracle ту же развилку держит `receiver_ownership.rs:76-78`: для метода очистки вызывается `check_nested`, а он проверяет и полезную нагрузку суммы.

НАХОДКА | К5 | `novac/src/check/calls.nv:144` (P14: аргумент consume-параметра должен быть временным или `consume`-биндингом) против `novac/src/check/consume_flow.nv:679` (`@flow_receiver_expr` вызывается после проверки аргументов) | mut-reopen | `sh docs/dev/hunts/novac/probes/2026-12-19-check-k5-receiver-end/mut-reopen/cmd.sh` | Oracle принимает (`ok: p.nv`), Carina выходит с 1: `p.nv:9 E_NOVAC_SUBSET parameter @ needs ownership … this argument is not one (P14)`. Строка 9 — `@leaf.drop()` внутри `mut`-метода; это дословно фикстура `consume_ok_reopen.nv`, которая стоит в корпусе как принимаемая. Отказ честный (подмножество, не молчаливый), но одна и та же программа в корпусе Oracle принята, а Carina её не читает; погашение поля через consume-метод поля в `mut`-методе — путь, о котором энфорс потока не знает, потому что до него не доходит. Возраст: та же строка и тот же код на родной базе `d8d93eeb6` (`d8-exe`) — старше i96.

НАХОДКА | К5 | `novac/src/pipeline/cfg_fn_test.nv:128-131` (тест ожидает ноль диагностик для `type Tx consume { n int }` + `fn Tx consume @drop() -> () {}`) против `novac/src/check/consume_receiver.nv:30-35` | empty-consume-method | `sh docs/dev/hunts/novac/probes/2026-12-19-check-k5-receiver-end/empty-consume-method/cmd.sh` | Тот же текст в пробе: Oracle и Carina выходят с 1 (`p.nv:4 … still owns its receiver on this path (D133-not-consumed)`). Прогон `nova test novac --filter cfg_fn --timeout 900` на этом дереве: `RUN-FAIL novac/src/pipeline/arg_order_test # FAIL: cfg function target controls must-consume body flow — cfg_fn_test.nv:131: assert failed: linux_diags.len() == 0` (первый прогон с таймаутом по умолчанию убит через 93 с — `TIMEOUT`, не результат). Утверждение `assert(linux_diags.len() == 0, …)` и правило i96 отвечают на один вопрос по-разному — либо тест устарел, либо правило шире задуманного.

Свидетели (расхождений не дали, приведены чтобы проба была полной):

- `throw-exit`, `shortcircuit-rhs`, `loop-then-end`, `cleanup-with-field`, `partial-then-whole` — оба компилятора отказывают, совпадает строка, расходится только код и текст (у Carina все отказы `E_NOVAC_LANG`). Проба `loop-then-end`: Oracle указывает две строки (7 и 9), Carina — одну (7).
- `control-accept`, `if-then-end` — оба принимают.
- `sum-payload-binding` — Oracle принимает `match consume @`, у которого полезная нагрузка `Full(l)` читается и не погашается; Carina форму не разбирает (`E_NOVAC_SUBSET`, четыре отказа на строках 7–9). Для трека novac это не находка: Carina отказывается вслух. Для Oracle это дыра того же класса, что и находка `cleanup-sum-payload`, но оракул не донор и не предмет этой охоты; строка приведена, чтобы окно увидело её.
- `emit-no-runtime-op` (клетка `lower × К5`) — C, который Carina выдаёт для consume-метода с `consume @` на обоих путях: тело — `if (stop) { return NOVA_UNIT; } return NOVA_UNIT;`, ни одного освобождения или вызова очистки (счётчик в конце `cmd.sh` — 0). Носитель `novac/src/lower/lowering.nv:385-387`. Находок нет.

Запуск всего набора из корня дерева:

```sh
set -eu
export NOVA_CARINA=<родная Карина этого дерева, без Oracle>
export NOVA_ORACLE=nova-cli/target/release/nova   # Oracle этого же дерева; "" — только родная Карина
p=docs/dev/hunts/novac/probes/2026-12-19-check-k5-receiver-end
for probe in control-accept throw-exit shortcircuit-rhs loop-then-end sum-payload-binding cleanup-with-field partial-then-whole nested-leaf-path rebind-then-drop mut-reopen if-then-end cleanup-sum-payload empty-consume-method emit-no-runtime-op; do
    test -s "$p/$probe/p.nv"
    sh "$p/$probe/cmd.sh"   # выход 3 — ошибка скрипта, а не отказ компилятора
done
```

Каждый `cmd.sh` печатает `oracle exit=N`, диагностические строки Oracle, `carina exit=N`, диагностические строки Carina (или `carina: no diagnostics`). Оба бинаря приводятся к абсолютному пути от корня репозитория ДО перехода в каталог пробы, поэтому `NOVA_CARINA` и `NOVA_ORACLE` можно задавать и абсолютно, и относительно корня; пустой `NOVA_ORACLE=` запускает только родную Карину. Oracle получает `NOVA_STD_PATH=<root>/std` (корень пакета), Carina — `<root>/std/src` и `NOVAC_SELF_PATH=<root>/novac/src`: различие преднамеренное, так каждый из них запускается во всём репозитории. Скрипт обязан запускаться из корня репозитория (иначе отказ с именем отсутствующего `nova.toml`), путь к самому скрипту может быть любым. Выход 0 — прогон состоялся; выход 3 — ошибка самого скрипта: `NOVA_CARINA` не задан или пуст, бинарь отсутствует или не исполняем, процесс не стартовал (выход 126, 127 или гибель по сигналу — 128+n), отказавший компилятор не напечатал ничего, либо строка его вывода — не JSON-объект (обрезанная строка, массив, простой текст). Отказ компилятора печатается и кодом скрипта не маскируется; строки режутся до 240 колонок только после разбора. Всё пишется в закрытый временный каталог вне дерева и удаляется на выходе. Матрица прогонов v3 (`v3/matrix.log`) и адресные мутации v4 (`v4/targeted.log`: обрезанный JSON, массив вместо объекта, простой текст, диагностический объект при выходе 0, выход 126/127, SIGKILL, SIGTERM, `NOVA_CARINA` не задан и пуст) лежат в поставке; диагностические строки совпадают с первым прогоном родной Кариной дословно. В каталоге 14 проб: у 9 Carina печатает диагностический объект, 4 приняты без вывода, одна — emit-проба клетки `lower`.

Стражи, которые это не держат: `check-novac-second-door.py` ищет дословные копии функций — `@flow_close_fields` и `check_nested` написаны на разных языках и копиями не являются. Фикстур с `match consume @`, суммой-получателем в методе очистки и reopen в consume-методе в `spec_tests/conformance/` за диапазон i96 нет; `t672_sum.nv` проверяет сумму только через явный `consume @`.

## Что обошёл и почему

- Возраст находок `rebind-then-drop` и `mut-reopen` измерен родной базой: `d8-exe` (родная Карина `d8d93eeb6`, ступень d8 цепочки, SHA-256 `086e4caaef17a66787e70629238f83bb4d96da2b47bd68cf5e9ca54f043b084d`) на тех же пробах без `consume @` (`base-probes/`): обеотказывают теми же кодами и на тех же строках, что и `43b96324d` (`native/base-differential.txt`). Обе старше i96; i96 их не создал и не закрыл.
- Юнит-тест std, который не компилируется на этом дереве тем же правилом (вне клеток охоты, приведён как сырье): `nova test std --filter os/proc` → `CODEGEN-FAIL std/src/os/proc_control/proc_control_test # std/src/os/proc_control/proc_control_test.nv:460:1: error: [D133-not-consumed] transfer or consume field @child before ending receiver ownership` — метод `Waiter consume @cleanup` ждёт `@child.wait()` и не передаёт `@child`. Файл за диапазон i96 не менялся (последний коммит `f5731496c`). Код не исправлял.
- `?`-выход из consume-метода (проба с `Result`): Carina отказывает вне подмножества (`E_NOVAC_SUBSET`, у оболочки нет экземпляра `Result`), Oracle отказывает `[D133-not-consumed]`. Дифференциал невозможен.
- Ресурс в `spawn` и в замыкании: Carina отказывает вслух (`outside the subset: a value of a must-consume type consumed inside a with, a spawn…`); Oracle принимает и перенос получателя в дочернее волокно, и следующее за ним `consume @`. Для novac находки нет.
- Импорт из соседнего модуля (`import ./lib.{Ticket}`): Carina отвечает `undeclared type name Ticket`, даже когда файл передан вторым аргументом. Форму отбирал по `p279_import`, но её макет (каталог с файлом того же имени) не помог; не разобрался, ошибка ли это пробы или подмножества. Oracle обе пробы (`imported-leak`, `imported-end`) отказывает — вторую верно: соседний модуль, а не тот же.
- Generic-получатель `[T consume]`: Carina вне подмножества (`generic parameters are not compiled yet`). Не проверял.
- Сумма с generic-полезной нагрузкой `[T consume]`: у Carina `@receiver_has_owned_payload` смотрит только `@is_owned_kind`, у Oracle — ещё и consume-bound параметр (`receiver_ownership.rs:43-46`). Пробы не ставил: generic вне подмножества.
- Handed-тела std с `consume @` (`Vec.destroy_empty`, `StringBuilder.into_str`, `File.close`): одна проба (`string_builder.into_str()`) принята обоими. Ложный `D133-receiver-scope` для std не поймал; искал только по этому вызову.
- Сравнение по emit с Oracle не делал: `consume @` в Oracle не кодогенится (`emit_c.rs` — только span), смотрел только C Карины.

## Противоречия

1. `novac/src/check/consume_shapes.nv:525-528`: «A nested record is closed when it moved whole or when every path below it is closed — the "empty container" of D133 "Assign in a Live consume field"» — против `compiler-codegen/src/types/receiver_ownership.rs:88-99`, где на выходе проверяется каждое непосредственное поле по имени и вложенные пути не различаются. Один вопрос — «закрыта ли запись `Inner consume`, у которой погашен лист `leaf`, а сама она не передана».
2. `novac/src/check/consume_shapes.nv:486-500`: путь с погашенным предком отказывает как used-after-consume при любом обращении — против `spec_tests/conformance/consume_ok_reopen.nv:1-4` («close → Consumed → rebind → Live … exit: Live ✅») для `mut`-метода в Oracle. Один вопрос — «можно ли присвоить полю, чьё прежнее значение ушло».
3. `novac/src/pipeline/cfg_fn_test.nv:128-131` («cfg function target controls must-consume body flow», ждёт `linux_diags.len() == 0`) — против `spec/decisions/02-types.md` § «Обязательство получателя (№672, D432)»: «В теле consume-метода типа с обязательным потреблением получатель сам несёт обязательство на каждом пути выхода. Это относится также к типу без полей и без `@cleanup`».
