# №2142 — производный `Equal` суммы резолвит параметр по имени в чужом модуле

Класс тот же, что №2131 (синтезированная ссылка на тип по голому имени). Носитель —
программа из трёх файлов (`n2142/`), без novac и без тестов: Оракул воспроизводит
дефект сам.

## Что в носителе

- `n2142/na.nv.txt` — `export type Node enum A(int) | B(int)`.
- `n2142/nb.nv.txt` — `#impl(Equal)` `export type Node enum Leaf | Val(int) | Span(int, int)`.
- `n2142/main.nv.txt` — зовёт `==` над обеими суммами через функции их модулей.

## Замер (2026-12-01, Linux)

Оба компилятора дают один и тот же отказ в сгенированном C:

- Оракул `origin/integrate/red-runtime` @ `cb6384824` (с фиксами №2131 `ddb314643`, `7b1774793`);
- `nova` ветки `integrate/carina-e2b2-w1` @ `98b75df38`.

Дословно (`oracle-error.txt`):

```
main.c:8873:54: error: no member named 'Val' in 'union Nova_5n21422na4Node'
main.c:8891:54: error: no member named 'Span' in 'union Nova_5n21422na4Node'
```

Инъецированный `Nova_Node_method_equal` суммы `nb.Node` (T31, `protocols/auto_derive.rs`)
получил параметр типа `na.Node` — первого модуля, где имя `Node` нашлось.

## Как повторить

Файлы улики хранятся с суффиксом `.txt` (правило №695): чтобы повторить,
скопируй их в рабочую копию рядом и сними суффикс. Нужны std и рантайм дерева
репозитория:

```sh
cd docs/plans/repro/2142-derived-equal-resolves-by-name/n2142
mkdir -p n2142-run && cp n2142/*.nv.txt n2142-run/ && cd n2142-run
mv main.nv.txt main.nv && mv na.nv.txt na.nv && mv nb.nv.txt nb.nv && mv nova.toml.txt nova.toml
nova build main.nv
```

## Контроль

Без `#impl(Equal)` (обе суммы, те же вызовы `==`) оба компилятора программу собирают:
`true false true false`.

## Кто чинит

Окно Оракула (решение интегратора): четыре CC-FAIL `nova test novac`
(`parse/`, `sem/any_is`, `lower/ir`, `check/anon_ctor_test`) — этот же дефект
на `serde/tagging_test.nv:49` против `novac/src/tree/tree.nv`.
