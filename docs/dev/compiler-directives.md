# Директивы компилятора Oracle

Действующий реестр: какие имена `#name` компилятор разбирает как свою директиву.
Ведётся для [D520](../../spec/decisions/03-syntax.md#current-d520): имя из этого
списка атрибуту недоступно (`E_ATTR_NAME_RESERVED`). Правило обновления — в
[rules-for-agents.md](rules-for-agents.md), раздел 4.

Замер: поток NovaUI 003, Oracle a7b78b064 (те же результаты на 3f635c13d),
`nova check`. Каждое имя подставлялось как `#name` перед `fn`, перед `type` и
перед полем записи; «узнаёт» — принято или выдана собственная диагностика, а не
общая `got `#``. Кандидаты собраны по строкам функций разбора атрибутов в
`parser/mod.rs`, поэтому **не исчерпывающий**.

| Позиция | Число | Имена |
|---|---|---|
| перед `fn` | 41 | `blocking`, `cancel_safe`, `cfg`, `coerce`, `default_handler`, `deprecated`, `doc`, `doc_alias`, `experimental`, `exclusive_fresh`, `exclusive_use`, `fn_eval_max_depth`, `from_fields`, `from_items`, `from_pairs`, `fuel`, `hide_doc`, `impl`, `no_copy`, `nooverflow`, `opaque`, `os_thread`, `owner_create`, `owner_use`, `parks`, `pub_to`, `pure`, `realtime`, `serde`, `share`, `since`, `stable`, `test_access`, `thread`, `trusted`, `unstable`, `unverified`, `verify`, `verify_timeout`, `wakes`, `zero_on_move` |
| перед `type` | 40 | те же без `realtime` |
| перед полем записи | 2 | `serde`, `visible_to` |

Два следствия для D520:

1. «Имя директивы» нельзя задать списком в норме — список растёт. Норма говорит
   «имя, которое компилятор разбирает как директиву», а список ведётся здесь.
2. `E_ATTR_UNKNOWN` заменяет общую ошибку разбора только для неизвестного имени
   перед `fn`, `type` и полем записи. Директива не на своём месте сохраняет
   собственную диагностику (например, `contract attributes … are only valid
   before fn`); неизвестное имя вне этих трёх позиций — общую ошибку D96.

Пометки к отдельным именам: `#blocking`, `#os_thread`, `#owner_create`,
`#owner_use` — сняты, дают `E_THREAD_REPLACED`; `#realtime(nogc)` со скобками
отвергается, `#realtime nogc` — принимается.
