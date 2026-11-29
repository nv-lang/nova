# №1030 — рецепт воспроизведения: пользовательский `Slot[T]` + `HashMap`

Реестр 221.1, строка №1030. Этап 1 (вариант А1) закрыл в чекере грани 1–2; грань 3
(кодоген, C-имена типов не манглятся по модулю — D504) открыта до этапа 2. Рецепт
носит именно пару «`HashMap` ↔ `Slot`» и показывает обе половины: что чекер уже чист
и что сборка всё ещё падает.

Файлы лежат с суффиксом `.txt`, чтобы их не подхватил ни один прогон корпуса.

## Как воспроизвести

Из корня репозитория:

```sh
D=spec_tests/conformance/p1030_repro            # внутри workspace: иначе не найдётся std
mkdir -p $D
cp docs/plans/repro/p1030/p1030_repro.nv.txt $D/p1030_repro.nv
cp docs/plans/repro/p1030/nova.toml.txt      $D/nova.toml

nova-cli/target/release/nova check $D
nova-cli/target/release/nova build $D/p1030_repro.nv -o /tmp/p1030_repro
rm -rf $D                                       # каталог не коммитить: сборка красная до этапа 2
```

Своя `nova.toml` с `package.name = "p1030_repro"` нужна, чтобы объявляющий файл был
модулём ДРУГОГО пакета — как `type Slot[T]` у внешнего пользователя.

## Ожидаемый результат

Замер 2026-11-29, Linux, ветка `fix/1030-a1-type-name-by-module`.

**До этапа 1** (`origin/integrate/1030-decision`, `96a2228a0`) — `nova check` отказывает
в ЧУЖОМ файле, четыре ошибки:

```
std/src/collections/hash_map/core.nv:90:15: error: [E7310] type `Slot` expects 1 type argument, but 2 were provided
std/src/collections/hash_map/core.nv:609:38: error: [E7310] type `Slot` expects 1 type argument, but 2 were provided
std/src/collections/hash_map/core.nv:610:23: error: [E7310] type `Slot` expects 1 type argument, but 2 were provided
std/src/collections/hash_map/core.nv:421:23: error: [E7301] cannot assign value of type `ParseBoolError` to the assignment target of type `Slot[K, V]`
```

**После этапа 1** — `nova check`: `PASS: 1  FAIL: 0`.

**После этапа 1** — `nova build` падает в кодегене (грань 3, этап 2; текст дословно,
9 ошибок C, все — один класс: оба `Slot` стали одним `Nova_Slot`):

```
p1030_repro.c:9139:45: error: no member named 'Occupied' in 'union Nova_Slot::(...)'
p1030_repro.c:9145:51: error: use of undeclared identifier 'NOVA_TAG_Slot_Tombstone'; did you mean 'NOVA_TAG_Slot_Empty'?
p1030_repro.c:9456:40: error: passing 'nova_int' (aka 'long') to parameter of incompatible type 'nova_str'
```

Признак окончания этапа 2: обе команды зелёные, программа печатает `41` и `Some(1)`.

## Что проверяется в корпусе, а что только здесь

* `spec_tests/conformance/w6_1030_type_name_by_module/` — та же пара имён
  (`Slot`, `HashMapIter`, `KeysIter`), `HashMap` импортирован, но не инстанцируется:
  чекер видит коллизию, кодоген её не касается. На базовой ветке — `CODEGEN-FAIL` с теми
  же `E7310`, после этапа 1 — `PASS`.
* С этапа 2 (P1, ветка `fix/1030-p1-d381-mechanism`) пара лежит в корпусе как end-to-end
  фикстура: `spec_tests/conformance/p1030_slot_beside_hashmap/` — та же пара имён, `HashMap`
  строится, значения сверяются с контролем под свободными именами. На базе
  `integrate/1030-a1-accept` она красная (`CC-FAIL`, `no member named 'Occupied' in 'union
  Nova_Slot'`), на фикс-ветке зелёная. Этот рецепт остаётся как минимальный `main`-носитель.
