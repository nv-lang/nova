# Research Nova

Справочные материалы: сравнения языков, бенчмарки, findings, заметки
под решения. Это **не планы** (что делать) и **не источники истины**
(те живут в `spec/decisions/`/`syntax.md`/etc), а **research-артефакты**.

## Схема нумерации

- `01-…`, `02-…` — research-документы по порядку создания.

## Текущие материалы

| # | Файл | О чём |
|---|---|---|
| 03 | [03-language-comparison-matrix.md](03-language-comparison-matrix.md) | Матрица: Nova vs 9 языков по 10 болям и 10 возможностям |
| 04 | [04-gc-comparison.md](04-gc-comparison.md) | GC: размер кода и runtime overhead (ZGC, Go, .NET, Erlang, OCaml...) |
| 05 | [05-go-mistakes-audit.md](05-go-mistakes-audit.md) | Аудит дизайна Nova по «100 Go Mistakes»: что закрыто, что воспроизводится |
| 06 | [06-field-visibility-go-kubernetes.md](06-field-visibility-go-kubernetes.md) | Field visibility в Go production code: kubernetes statistical audit (35239 fields, 11099 structs; 59% public / 41% private; layer-dependent distribution) — validates Nova D47 public-default |
| 07 | [07-unified-record-tuple-syntax.md](07-unified-record-tuple-syntax.md) | Unified record/tuple syntax: `{}` для обоих, аллокация как модификатор |
| 08 | [08-int-width-and-literal-inference.md](08-int-width-and-literal-inference.md) | Int-ширина (i32 vs i64), signed vs unsigned для len/cap/index, literal inference (Rust narrow-fallback vs Zig comptime_int), pointer interactions gap — research foundation для D226 + D227; industry baseline 10 языков; Stroustrup/Rust regrets cited; pointer-aware amendments pending |
| 09 | [09-precise-gc-decision-2026.md](09-precise-gc-decision-2026.md) | Precise GC decision 2026: стратегия замены Boehm (рекомендация Option B — Hybrid); родитель Plan 83.13 |
| 10 | [10-unicode-test-data-storage.md](10-unicode-test-data-storage.md) | Как хранят тяжёлые Unicode-тест-данные (Go/Rust/TS/Kotlin-Java/ICU/CPython) → рекомендация regenerate-on-demand; родитель Plan 156 |
| 11 | [11-stdlib-method-resolution-reachability.md](11-stdlib-method-resolution-reachability.md) | Stdlib-методы на примитивах + достижимость (Rust/Swift/Zig/Go): import-vs-no-import ⊥ ленивый-анализ-vs-линкер-срез; наши замеры (отсева в codegen НЕТ) → рекомендация reachability-codegen; родитель Plan 159 |
| 15 | [15-flagship-concurrency-showcase.md](15-flagship-concurrency-showcase.md) | Флагманское демо: живая визуализация конкурентных запросов (агрегатор). Отбор идеи из 5; SSE-транспорт; визуал swimlanes+waterfall (A+C); **дизайн и архитектура бека** на реальных примитивах (эффекты/supervised-spawn/handler-подмена/D28); gap'ы 91-Ф.6 и зависимости 173/178; родитель будущего Plan 187 |
| 16 | [16-consume-pattern-auto-move.md](16-consume-pattern-auto-move.md) | consume-паттерны payload сумм (`Ok(consume s)`): замеры оракула (E_CONSUME_PATTERN_REQUIRED, generic-эрозия map_err, расхождение check↔emit на mode-перегрузках с consume-аргументом), два варианта освобождения от маркера; вердикт: **В1 (только чистый авто-перенос) — рекомендован, В2 (авто-consume принуждает переноз) — на подумать**; под решение владельца (D157/D180) |
| 17 | [Критическое исследование Nova 0.1.19](17-nova-language-review.md) | 31.12.2026 · Nova 0.1.19 (Oracle) · Слабые места языка и стандартной библиотеки, сравнение с индустрией и критерии улучшений |
| 18 | [Оптимистичный взгляд на Nova 0.1.19](2026-12-31-nova-optimistic-review.md) | 31.12.2026 · Сравнение с другими языками, границы гарантий и предложения по развитию |
| 19 | [Метапрограммирование и модели](17-metaprogramming/README.md) | Атрибуты, рефлексия, преобразования записей, serde, валидация и проверка на Kanban |

> Нумерация начинается с 03, потому что 01 и 02 переехали в отдельную
> репу с черновиками публикаций.

## Утверждённые решения Oracle 0.1.20

- [Статические пакеты Nova и маршрутизация Polaris](2026-12-26-static-packs-polaris.ru.md) — единый целевой синтаксис D69, D514 и D528–D530, примеры и проверки совместимости.

## Связанные директории

- [docs/plans/](../../plans/) — планы (что и когда делаем)
