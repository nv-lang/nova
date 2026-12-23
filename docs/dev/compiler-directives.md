# Директивы компилятора Oracle

Действующий реестр: какие имена `#name` компилятор разбирает как свою директиву.
Ведётся для [D520](../../spec/decisions/03-syntax.md#current-d520): имя из этого
списка атрибуту недоступно (`E_ATTR_NAME_RESERVED`). Правило обновления — в
[rules-for-agents.md](rules-for-agents.md), раздел 4.

Замер: поток NovaUI 003, Oracle 31ca02c7b и 3f635c13d, `nova check`. Каждое имя
подставлялось как `#name` перед `fn`, перед `type` и перед полем записи; «узнаёт» —
принято или выдана собственная диагностика, а не общая `got `#``. Кандидаты — все
имена при `#` в исходниках компилятора и все строки функций разбора атрибутов,
поэтому список **не исчерпывающий по построению**: имя, которого нет ни там, ни
тут, в таблицу не попало.

| Позиция | Число | Имена |
|---|---|---|
| перед `fn` | 44 | `blocking`, `cancel_safe`, `cfg`, `coerce`, `default_handler`, `deprecated`, `doc`, `doc_alias`, `experimental`, `exclusive_fresh`, `exclusive_use`, `fn_eval_max_depth`, `forbid`, `from_fields`, `from_items`, `from_pairs`, `fuel`, `hide_doc`, `impl`, `no_copy`, `nooverflow`, `opaque`, `os_thread`, `owner_create`, `owner_use`, `parks`, `pub_to`, `pure`, `realtime`, `serde`, `share`, `since`, `stable`, `test_access`, `thread`, `thread_affine`, `trusted`, `unsafe`, `unstable`, `unverified`, `verify`, `verify_timeout`, `wakes`, `zero_on_move` |
| перед `type` | 40 | те же без `realtime` |
| перед полем записи | 3 | `serde`, `visible_to`, `guarded_by` |

Два следствия для D520:

1. «Имя директивы» нельзя задать списком в норме — список растёт. Норма говорит
   «имя, которое компилятор разбирает как директиву», а список ведётся здесь.
2. `E_ATTR_UNKNOWN` заменяет общую ошибку разбора только для неизвестного имени
   перед `fn`, `type` и полем записи. Директива не на своём месте сохраняет
   собственную диагностику (например, `contract attributes … are only valid
   before fn`); неизвестное имя вне этих трёх позиций — общую ошибку D96.

Список в компиляторе — `DIRECTIVE_NAMES` в `compiler-codegen/src/ast/mod.rs`:
имя, которого там нет, парсер читает как применение объявленного атрибута (D520).
Оба списка правятся вместе.

Пометки к отдельным именам: `#blocking`, `#os_thread`, `#owner_create`,
`#owner_use` — сняты, дают `E_THREAD_REPLACED`; `#thread_affine` — снят, даёт
`E_THREAD_AFFINE_REMOVED`; `#unsafe` перед `fn` — снят, даёт
`E_UNSAFE_ATTR_DEPRECATED`; `#forbid` перед объявлением даёт собственный отказ
(он level-атрибут модуля); `#realtime(nogc)` со скобками отвергается,
`#realtime nogc` — принимается.
