# Modules — модули, импорты, видимость

Решения этой группы определяют, как код Nova организован в файлы и
как видимость деклараций контролируется между модулями.

## Терминология иерархии

Код Nova организован в **четыре уровня** — сверху вниз:

```
Workspace   — nova.toml с [workspace]; группирует пакеты (monorepo). Опционально.
  └─ Пакет  — [package] name + version; свой nova.toml; единица версии,
     │         зависимости и публикации. Библиотека по умолчанию + бинари ([[bin]]).
     └─ Модуль — файл `X.nv` или папка `X/` с peer-файлами; `module parent.target`;
        │        единица namespace и импортов.
        └─ Item — fn / type / effect / protocol / const внутри модуля.
```

- **Workspace** — `[workspace]` в `nova.toml` (`members = [...]`). Monorepo
  из нескольких пакетов. Опционально — одиночный пакет workspace не требует.
- **Пакет (package)** — директория с `[package]` (`name` + `version` —
  обязательны, [D78](#d78-package-tooling-novatoml-novalock-registry-chain-workspace)).
  Имя пакета = имя его директории. Единица **версионирования**,
  **зависимости** (`[dependencies]`) и **публикации** (registry). Также —
  граница относительных импортов `./`/`../`.
- **Модуль (module)** — файл `X.nv` либо папка `X/` с peer-файлами внутри
  пакета; объявляется `module parent.target` ([D29](#d29-модули-и-импорты)).
  Единица **namespace** и **импорта**.
- **Item** — объявление внутри модуля (функция, тип, эффект, протокол,
  константа). Единица **видимости** — `export` или приватно
  ([D5](#d5-видимость-только-export-или-приватно)).

**Соответствие терминов в других языках.** Go «переворачивает» названия —
если думать в Go-терминах, легко перепутать:

| Nova | Go | Cargo (Rust) | npm |
|---|---|---|---|
| модуль (namespace) | package | module внутри crate | — |
| пакет (единица версии/зависимости) | module (`go.mod`) | package / crate | package |

Nova-«пакет» = Go-«module» = Cargo/npm-«package». С Cargo и npm
терминология совпадает; расходится только с Go.

---

| # | Решение |
|---|---|
| [D5](#d5-видимость-только-export-или-приватно) | Видимость: только `export` или приватно |
| [D29](#d29-модули-и-импорты) | Модули и импорты |
| [D47](#d47-видимость-деклараций) | Видимость деклараций (расширение D5) |
| [D78](#d78-package-tooling-novatoml-novalock-registry-chain-workspace) | Package tooling: `nova.toml`, `nova.lock`, registry chain, workspace |
| [D99](#d99-conditional-compilation-filename-suffix--cfg) | Conditional compilation: filename suffix + `#cfg` |
| [D100](#d100-_modulenv-peer--module-config-convention) | `_module.nv` peer — module-config convention |
| [D101](#d101-doc-attribute--module-level-inline-documentation) | `#doc` attribute — module-level inline documentation |
| [D134](#d134-symbol-mangling-v0--c-имена-свободных-функций) | Symbol mangling v0 — C-имена свободных функций |
| [D369](#d369-межпакетный-импорт--только-через-объявленную-зависимость) | Межпакетный импорт — только через объявленную `[dependencies]`-зависимость |
| [D139](#d139-version-диапазоны-git-зависимостей--резолв-по-тегам-репозитория) | Version-диапазоны git-зависимостей — резолв по тегам репозитория |
| [D140](#d140-effect-aware-зависимости--effect-surface-и-forbid-на-границе) | Effect-aware зависимости — effect-surface и `forbid` на границе |

---

## D5. Видимость: только `export` или приватно
<a name="current-d5"></a>
<!-- feature: modules; revised-by: D47; revises: - -->

### Что
Два уровня видимости: **`export`** (экспортируется из модуля) и
**ничего** (приватно для модуля). Никаких `protected`, `internal`,
`package-private`. Полная семантика — в [D47](#d47-видимость-деклараций).

### Правило

```nova
export fn process(...)        // видна снаружи модуля
fn helper(...)                // видна только внутри
```

Применяется ко всем видам деклараций — `type`, `fn` (свободная,
static, метод), `const`, `let`, `protocol` ([D42](02-types.md#d42)).

### Почему

- **Go видимость через CamelCase** мешает называть вещи естественно.
- **Java/C# четыре уровня** — overkill, никто не помнит правила.
- **Два уровня** — достаточно для 99% случаев, остальное решается
  через структуру модулей.

### Что отвергнуто

- **`pub` (Rust-стиль)** — сначала использовался, заменён на `export`:
  - **Симметрия с `import`** — `export X` / `import X` точные
    противоположности.
  - **Освобождает `use`** для embed/delegation внутри `type`
    ([D39](02-types.md#d39)). В Rust `pub` + `use` оба про модули; в
    Nova `use` уже занят embed'ом.
  - **AI-first** — слово длиннее, но смысл прозрачнее без знания
    Rust-сокращений.
- **`protected`/`package-private`** — сложно, никто не помнит.

### Связь

- [D29](#d29-модули-и-импорты) — полный синтаксис `import`/`export`.
- [D47](#d47-видимость-деклараций) — детали по полям, методам, type-level.
- [03-syntax.md → D30](03-syntax.md#d30) — naming правила; `priv` field modifier для visibility (D220).

### Эволюция

Изначально использовалось `pub` (Rust-style), заменено на `export` для
симметрии с `import`. Подробно — [history/evolution.md](history/evolution.md).

**Enforcement (Plan 81 Ф.1, 2026-05-21).** До Plan 81 флаг `is_export`
был информационным — не-`export` элементы импортированного модуля были
доступны снаружи (нарушение этого D-блока). Plan 81 Ф.1 ввёл реальный
enforcement: type-checker скрывает не-`export` top-level элементы за
границей модуля; обращение к приватному → выделенный диагностик.
Уровень — как Go (Caps) / Rust (`pub`) / TS (`export`). Peer-файлы
folder-модуля и `_test.nv` сохраняют white-box доступ к приватному
(внутри границы модуля).

---

## D29. Модули и импорты
<a name="current-d29"></a>
<!-- feature: modules; revised-by: D288 D289 D291 D495; revises: - -->

> **Target-conditional function names:** D495 filters inactive function rows before
> D29 name shadowing; all other import and namespace rules remain unchanged.

> **2026-05-12 (rev-2):** modulу разрешено быть **multi-file**
> (folder = module, Go-style peers). Все файлы в папке объявляют
> один и тот же `module X` и share namespace. Single-file модули
> продолжают работать. См. подраздел «Модуль — файл или папка».
>
> **2026-05-13 (rev-3):** module declaration format = **`parent.X`**
> (parent folder + target name) для **обоих** случаев (single-file
> и folder-module). См. подраздел «Объявление модуля».
>
> **2026-05-22 (rev-4):** добавлены **относительные импорты** `./` / `../`
> — package-scoped (Plan 84). См. подраздел «Относительные импорты».

### Что
**Модуль — это файл `X.nv` ИЛИ папка `X/` с одним или несколькими
`.nv` файлами.** Все файлы папки-модуля объявляют `module <parent>.<X>`
(одинаковый для всех peers) и **share namespace** (как в Go).
Имя модуля объявляется первой строкой `module parent.name`. Импорт
через `import path.to.module.{Names}`. Wildcard и циклические импорты
запрещены. Re-export — `export import`.

### Правило

#### Модуль — файл или папка

**Single-file** (раньше единственный вариант):

```nova
// admin/audit.nv
module admin.audit                              // parent=admin, name=audit
```

**Multi-file (folder = module, peers)** — для больших модулей. Все
файлы в папке объявляют **одинаковый** `module <parent>.<X>` (где
parent — родитель папки `X/`, X — имя самой папки) и share namespace —
функции/типы из одного файла видны в другом без import:

```
app/admin/
├── users.nv          module app.admin     (peer; parent=app, name=admin)
├── audit.nv          module app.admin     (peer)
├── permissions.nv    module app.admin     (peer)
└── helpers.nv        module app.admin     (peer; internal, без export)
```

Все 4 файла начинаются с `module app.admin`. Если какой-то файл
объявляет другое имя (например `module admin` или `module app.admin.users`)
— compile error.

**Sub-modules — через nested folders, не через single peer file:**

```
app/admin/
├── users.nv               module app.admin            (peer)
└── billing/               
    ├── invoice.nv         module admin.billing        (peer; parent=admin, name=billing)
    └── subscription.nv    module admin.billing        (peer)
```

`app/admin/billing/` — это **независимый** модуль `admin.billing`.
Файлы в нём peers друг другу, но **не** peers с `app/admin/users.nv`.
Чтобы использовать invoice из users.nv, нужен явный
`import admin.billing.{Invoice}`.

**Конфликт `X.nv` + папка `X/` на одном уровне — Rule E** (Plan 42,
2026-05-14; spec sync 2026-05-19 в рамках Plan 62 cleanup):

`X.nv` single-file и папка `X/` рядом сосуществуют по правилам:

- **(a) Conflict** — `X/` содержит direct `.nv` файлы, **который объявляет
  `module <parent>.X`** (т.е. peer-files of folder-module `X`).
  В этом случае `X.nv` и `X/peer.nv` оба claim'ят name `X` (parent=tame).
  Compile error «ambiguous module 'X'».
- **(b) Валидно (facade pattern)** — `X.nv` существует и `X/` содержит
  **только nested sub-modules** (declaring `module X.<sub>`), либо
  только sub-folders без direct `.nv`. В этом случае `X/` — не module,
  а namespace-container; `X.nv` — single-file module `X` который может
  re-export'ить nested sub-modules через `export import X.<sub>.{...}`.

**Example facade pattern (Plan 62 splittable prelude):**

```
std/
├── prelude.nv                 module std.prelude (facade re-export)
└── prelude/                   (namespace-container, не module)
    ├── core.nv                module prelude.core (independent sub-module)
    ├── runtime.nv             module prelude.runtime (independent sub-module)
    └── ...
```

`std/prelude.nv` объявляет `module std.prelude` и через `export import
std.prelude.core.{...}` re-export'ит declarations из nested sub-modules.
`std/prelude/core.nv` объявляет `module prelude.core` (parent=prelude,
target=core — rev-3 правило). Каждый sub-module независим, peers
только внутри своей папки. См. также `docs/plans/42-folder-modules.md`
Rule E и Plan 62.

#### Объявление модуля — правило `parent.X`

```nova
module parent.name                          // первая строка файла
```

**Универсальное правило (rev-3):** `module = <parent_of_target>.<target_name>`

где:
- **target** = file basename (для single-file) или folder name
  (для folder-module peer).
- **parent_of_target** = имя directory **сразу над** target.

Примеры:

| Файл | parent | target | declaration |
|---|---|---|---|
| `app/main.nv` (single-file) | `app` | `main` | `module app.main` |
| `app/admin.nv` (single-file) | `app` | `admin` | `module app.admin` |
| `app/std/admin.nv` (single-file) | `std` | `admin` | `module std.admin` |
| `app/std/user/admin.nv` (single-file) | `user` | `admin` | `module user.admin` |
| `app/admin/users.nv` (peer of folder `admin/`) | `app` | `admin` | `module app.admin` |
| `app/std/encoding/hex.nv` (single-file) | `encoding` | `hex` | `module encoding.hex` |
| `app/std/encoding/json/parse.nv` (peer of `json/`) | `encoding` | `json` | `module encoding.json` |
| `app/std/encoding/json/stringify.nv` (peer of `json/`) | `encoding` | `json` | `module encoding.json` |

**Свойства правила:**

1. **Declaration обычно 2 segments** (parent.target), не зависит от
   глубины nesting. Исключение — `internal/` (rev-3.1, см. ниже).
2. **Refactor safety:** при move файла или папки compiler сравнивает
   declaration с (parent, target) пары и эмитит error при mismatch.
3. **Folder-module и single-file consistent:** оба используют parent.X,
   нет split-личностей в codebase.
4. **Cycle detection и import resolution** работают через
   полный **filesystem path** (compiler ведёт internal mapping
   `decl ↔ canonical path`); declaration — это **identity check**,
   не routing key.

> **Амендмент — keying-семантика реестра модулей (D78 rev-4, Plan 202,
> 2026-07-13).** П.4 выше корректно описывал НАМЕРЕНИЕ («declaration —
> identity check, не routing key»), но до Plan 202 внутренний реестр
> модулей (diamond-dep dedup + cycle-guard резолвера, `ModuleSigTable`
> сигнатурного pre-pass'а) фактически **키ировался по declaration**, а не
> по canonical path. Следствие: **декларация обычно 2 сегмента** (п.1) и
> зависит только от (parent, target) — по построению НЕ уникальна для
> глубоких деревьев (два разных поддерева с совпавшим `(parent, target)`
> вынуждены D29 rev-3 к ОДИНАКОВОЙ декларации). Дубль decl из разных
> физических модулей тихо ГЛОТАЛ экспорты второго (реестр считал его уже
> resolved) — без diagnostics, с обманным «undefined identifier» на
> call-site (research 2026-07-13-module-naming-two-segment-review.md §2а,
> маркер `[M-d78-duplicate-decl-module-swallow]`).
>
> **Фикс:** реестр модулей (резолвер + sig-table) теперь **키ируется по
> canonical filesystem path** — ровно как задумано п.4. Следствие:
> **дубль declaration из РАЗНЫХ физических модулей — легален и безвреден**
> (оба резолвятся, оба namespace живы). Declaration остаётся **чистой
> чексуммой + битом членства** (п.2 refactor safety, peer vs независимый
> модуль — см. «Модуль — файл или папка» выше) — НИКОГДА не источником
> identity для реестра. Mangling/codegen-слой (D307 file-discriminated
> free-fn, D381 collision-aware types) синхронно расширен: при декларации,
> расшаренной ≥2 физическими модулями в одном compile unit, C-символ
> дополнительно дизамбигьюируется физической идентичностью (canonical
> path), не только декларацией — иначе тот же класс дефекта воспроизвёлся
> бы на уровне C-имён (redefinition).
>
> Ретракция rev-3.1 (`internal/` 3-сегментное исключение) как ставшей
> ненужной заплаткой вокруг ИМЕННО этого дефекта — отдельный followup
> (Plan 202 Ф.4, backlog; НЕ выполнена в этом слиянии — internal/-паттерн
> продолжает работать неизменным, просто более не единственный обходной
> путь).

**Diagnostic codes (compiler enforcement):**

| Код | Кogда |
|---|---|
| `E_D78_MODULE_PATH_MISMATCH` | declaration не matches rev-3 (`parent.target`) — hard error. Покрывает и rev-1 legacy form (full path от package), и любые иные несоответствия. |

**Bug history:**
- До **2026-06-01** compiler принимал И rev-3 И rev-1 legacy form
  **silently** (no warning), что hid'ило accumulated drift между spec
  и corpus.
- **2026-06-01 (bug fix):** добавлен warning `W_D78_REV1_DEPRECATED` +
  migration script `scripts/tools/d78_audit_migrate.py`.
- **2026-06-01 `[M-D78-strict-removal]` ✅:** после полной миграции
  corpus (~846 files) rev-1 acceptance удалён. rev-1 form теперь →
  hard error `E_D78_MODULE_PATH_MISMATCH`. Warning `W_D78_REV1_DEPRECATED`
  retired (на практике никогда не сработает — rev-1 form ловится раньше
  как mismatch). См. `compiler-codegen/src/manifest.rs`
  `check_module_path_with_kind` и [Эволюция D29](#эволюция-d29) ниже.

#### rev-3.1: `internal/` extended naming (Plan 42.13)

> **2026-05-14 (rev-3.1):** single-file и folder-module внутри
> `internal/` получают **3-segment** declaration `owner.internal.target`.

Без этого исключения у нескольких модулей со своими `internal/`
получались бы **одинаковые** declarations:

```
admin/internal/token.nv     → module internal.token   ← collision
billing/internal/token.nv   → module internal.token   ← collision
```

С rev-3.1:

| Файл | owner | declaration |
|---|---|---|
| `admin/internal/token.nv` (single) | admin | `module admin.internal.token` |
| `billing/internal/token.nv` (single) | billing | `module billing.internal.token` |
| `admin/internal/codec/enc.nv` (peer of `codec/`) | admin | `module admin.internal.codec` |

**Edge case:** если `internal/` САМА folder-module (peers лежат прямо
в `internal/`, не в sub-folder) — declaration = `owner.internal`
(2 segments, без дублирования `internal.internal`):

| Файл | declaration |
|---|---|
| `folder_internal/internal/encode.nv` (peer) | `module folder_internal.internal` |
| `folder_internal/internal/token.nv` (peer) | `module folder_internal.internal` |

- **owner** = directory сразу перед `internal`. Если `internal` на
  root level — owner = package name.
- **target** = file basename (single-file) или folder name
  (folder-module peer).
- Берётся **первый** `internal` сегмент в path. Nested `internal/`
  глубже одного уровня не поддерживается.

**Import** для `internal/` тоже использует full path:
`import admin.internal.token.{make_token}` — но только из `admin.*`
descendants (правило H).

**Import — полный путь от корня пакета либо относительный** (`./` / `../`,
rev-4 — см. подраздел «Относительные импорты»):

```nova
import std.encoding.hex.{decode}            // полный путь от корня пакета
import ./sibling.{decode}                   // относительный — сосед (rev-4)
```

Compiler находит модуль по filesystem path, проверяет что declaration
matches `(parent, target)` пары, и связывает с full path.

Один файл = одна `module parent.name` декларация. Никаких
`module X { ... }`-блоков внутри файла.

#### Структура проекта

```
project/
├── main.nv                  module project.main       (single-file)
├── admin/                                             (folder-module)
│   ├── users.nv             module project.admin
│   ├── audit.nv             module project.admin
│   ├── permissions.nv       module project.admin
│   └── helpers.nv           module project.admin
├── http/                                              (folder-module)
│   ├── server.nv            module project.http
│   ├── client.nv            module project.http
│   └── handler/                                       (nested folder-module)
│       ├── auth.nv          module http.handler
│       └── log.nv           module http.handler
└── nova.toml                манифест проекта
```

Корень пакета — `project/`. Single-file `main.nv` = module
`project.main` (parent=project, target=main). Folder `admin/` (с 4
файлами) = module `project.admin` где все 4 файла peers. Nested folder
`http/handler/` = независимый module `http.handler` (parent=http,
target=handler). Где лежит `nova.toml` и как устроен пакет — это
**tooling**, см. открытые вопросы.

#### Visibility внутри folder-module

- `export` — public наружу (вне модуля).
- Без `export` — module-private: видно из **всех файлов того же
  module** (всех peers в folder).

Это даёт **internal helpers**: `_helpers.nv` без `export fn helper()`
видна из `users.nv`, `audit.nv`, etc. — но **не** извне `admin`.

#### Test isolation — `_test.nv` suffix (Plan 42 правило F)

Peer-файл с suffix `_test.nv` (basename ends with `_test`) — **test-
only**. Включается в test mode (`nova test`), исключается из release
build (`nova build` / `nova run`). Имеет full доступ к module-private
items как обычный peer (для close-box testing).

```
admin/
├── users.nv          (production peer, всегда compiled)
├── users_test.nv     (test-only peer, только в test mode)
└── helpers.nv        (production peer)
```

Аналог Go `*_test.go`. Inline `test "..."` блоки в production-peer-
файлах работают как раньше (test-runner их собирает, codegen
исключает из release).

#### Internal modules — `internal/` directory (Plan 42 правило H)

Folder `<X>/internal/<...>` доступен **только** из `<X>/...`
descendants (Go-style library boundary).

```
admin/
├── users.nv                              (peer of admin)
└── internal/
    ├── token.nv                          module admin.internal
    └── crypto.nv                         module admin.internal (peer)
```

- `admin/users.nv` может `import admin.internal.{Token}` — OK
  (descendant of `admin`).
- `http/handler.nv` НЕ может `import admin.internal.{Token}` —
  compile error «cannot import internal module from outside parent».

Critical для production library development: refactor internal без
breaking external API.

#### File-level `#forbid` attribute (Plan 42 Sub-plan 42.1)

> **Амендмент D63 2026-12-09, второе правило**
> ([04-effects.md](04-effects.md#current-d63)): в атрибуте `#forbid` эффекты тоже
> разделены пробелом, как в блоке `forbid`; запятая разделителем не является.
> Основание: единый разделитель для списков эффектов во всех конструкциях.

Attribute `#forbid Eff1 Eff2` **перед** `module X` declaration
(Plan 42.16) applies к **этому файлу** (per-file scope). Все
functions/tests в этом файле получают forbidden effects. Separator между
эффектами — пробел; запятая не является разделителем.

**Граница списка.** Список эффектов заканчивается концом строки атрибута:
следующий атрибут или объявление `module` в список не поглощается.

```nova
#forbid Net Fs
module admin

// все fn в этом файле гарантированно не используют Net/Fs.
export fn create_user(name str) Db -> User { ... }
```

**Semantics:**

- **Per-file scope.** Применяется только к этому файлу. Peers
  folder-module имеют независимые `#forbid` declarations
  (intentional — peers равноправны).
- **Layered с function-scope** D63. Function-internal `forbid X { body }`
  union'ится с file-level forbid.
- **`#requires` отвергнут.** Module-level implicit effects (auto-injected
  в function signatures) противоречат AI-first explicit principle
  (D62 «эффекты в сигнатуре»). Используй explicit `Eff` в каждой
  signature как обычно.

**Cross-peer consistency:** convention — programmer пишет одинаковый
`#forbid` в каждом peer module если хочет module-wide constraint.
Compiler **не** auto-propagates between peers (peers равноправны).
Lint rule (sub-plan 42.7) — warn при inconsistent `#forbid` declarations
between peers same module.

#### Импорт

```nova
// импорт одного имени
import std.io.File

// импорт нескольких имён из модуля
import std.io.{File, Reader, Writer}

// импорт модуля как namespace
import std.collections                          // → std.collections.HashMap

// алиас одного имени
import std.option.Option as Opt

// алиас модуля
import std.collections as cols                  // → cols.HashMap

// смешанный — несколько имён с алиасами
import std.io.{File as F, read_all}
```

Импортированные имена попадают в **локальный скоуп модуля**. После
импорта используются без префикса (если не объявлен namespace-импорт).

#### Относительные импорты `./` / `../` (rev-4, Plan 84)

Импорт без префикса — **абсолютный** (путь от корня пакета). Префиксы
`./` и `../` делают импорт **относительным** — путь резолвится от
директории импортирующего файла:

```nova
import ./sibling.{Name}            // модуль в директории текущего файла
import ../neighbor.{Name}          // на уровень вверх
import ../../shared.types.{T}      // на два уровня вверх, затем путь
export import ./facade_part.{X}    // re-export относительного модуля
import ./sub.{Y} as Z              // алиасы — как обычно
```

- `./` — директория импортирующего файла; `../`×n — n уровней вверх.
- После префикса — обычный точечный путь, резолвящийся от выбранной
  директории (теми же правилами, что абсолютный — от корня пакета).
- **Префикс — синтаксический дискриминатор:** `import a.b` всегда
  абсолютный, `import ./a` / `import ../a` всегда относительный —
  неоднозначности нет by construction, правило приоритета не нужно.
- `./` не может сопровождаться `../` (`.././x` — ошибка); для подъёма
  пишется `../` напрямую.

**Граница пакета — жёсткая.** Относительный импорт **не может выйти за
корень своего пакета** (директория ближайшего `nova.toml`). Цепочка
`../`, ушедшая выше корня пакета → **compile error**. Межпакетные
ссылки — только полным путём от корня. Это сохраняет package-уровневую
location-independence (Rust-модель `super`/`self` внутри крейта; Go
относительных импортов не имеет — слишком строго; TS — безграничные,
`../../../`-hell — слишком вольно; Nova берёт середину).

**Почему это не противоречит AI-first.** Явный префикс `./`/`../` сам
по себе — сигнал «это сосед, внутри пакета»; читатель (и LLM) видит
ровно это, без поиска «откуда имя». Нарушал бы локальность только
безграничный *межпакетный* относительный импорт — он запрещён границей
пакета.

Относительные импорты резолвятся в canonical filesystem path — поэтому
cycle-detection и `internal/` rule H применяются к ним без изменений.

#### Wildcard `import x.*` — запрещён

```nova
import std.io.*                                 // ❌ ошибка компиляции
```

Причины запрета:

1. **Скрывает источник.** Программист и LLM не видят, откуда пришло
   имя.
2. **Ломает at-distance.** Добавление имени в импортируемый модуль
   может конфликтовать с локальным — breaking change библиотек.
3. **AI-first** — LLM не должен искать «откуда `File`» по 10 импортам.

#### Циклические импорты — запрещены — ОТМЕНЕНО

> **ОТМЕНЕНО D291** (Plan 162, 2026-06-16): межмодульные циклы РАЗРЕШЕНЫ —
> cycle-detection заменена cycle-guard'ом («Amended Plan 42 Rule A»). Действующая
> норма — в [D291](#d291); текст ниже оставлен КАК ИСТОРИЯ решения.
>
> **Почему отменённое ОСТАВЛЕНО, а не затёрто** (и эта фраза здесь стоит нарочно,
> чтобы через месяц цитату не «прибрали» как мусор): читатель, пришедший в D29
> по ссылке или поиском, должен понять, что он не сумасшедший, а прочёл УСТАРЕВШЕЕ.
> Стёртое правило возвращается: следующее окно, не найдя ответа, почему циклы
> нельзя, предложит запретить их заново.
>
> **В силе ОСТАЁТСЯ соседнее правило той же фразы выше** («Wildcard и циклические
> импорты запрещены»): запрет `import x.*` НЕ отменялся никогда. Одна фраза
> несёт ДВА правила, из которых отменено только одно, — поэтому она и не правится
> удалением слова: вычеркнув полфразы, потеряли бы действующий запрет.
>
> *Правка редакционная (2026-09-18, окно Карины, форма согласована с интегратором):
> норма не меняется — она принята D291 два с половиной месяца назад, а текст D29
> всё это время говорил обратное. Найдено агентом-читателем при разборе форм импорта.*

```nova
// модуль A
module app.a
import app.b.SomeType

// модуль B
module app.b
import app.a.AT                                 // ❌ cycle a → b → a
```

Compile error с указанием полного цикла. Решается выделением общих
типов в третий модуль (`app.shared`), который импортируется обоими.

> **ТЕКСТ ВЫШЕ И ПРИМЕР С КРЕСТОМ — ИСТОРИЯ, А НЕ НОРМА.** Сегодня такой цикл
> НЕ ошибка: резолвер держит cycle-guard (D291), и выделение в `app.shared`
> остаётся СОВЕТОМ по устройству, а не требованием компилятора.

#### Re-export

```nova
module app.facade

export import std.io.{File, Reader}             // File и Reader доступны
                                                //  как app.facade.File, app.facade.Reader
export import std.collections.HashMap as Map    // алиас при re-export
```

`export import X` делает имя `X` доступным **извне моего модуля**, как
если бы оно было объявлено в нём. Полезно для facade-модулей.

#### Конфликты имён

Если импортированное имя совпадает с локальным или другим импортом —
**ошибка компиляции**. Решается алиасом через `as`:

```nova
import std.option.Option
import my.Option as MyOption

ro x Option[int] = Some(42)                    // std.option.Option
ro y MyOption = ...                            // my.Option
```

#### Prelude — без `import`

Prelude ([08-runtime.md → D26](08-runtime.md#d26)) — `Option`, `Result`,
`Some`, `None`, `Ok`, `Err`, `Error`, `never`, базовые типы,
стандартные эффекты, `print`/`println`/`panic` — **автоматически в
скоупе**, без `import`.

Это **не противоречит** «нет неявных импортов»: prelude документирован,
LLM знает фиксированный список — «известная имплицитность», не магия.

### Почему

1. **Модуль = file ИЛИ folder** — small things stay small (single-file
   для маленьких модулей, AI-friendly: open file = full module);
   big things scale gracefully (folder-module когда модуль вырастет
   >800 LOC; нет facade boilerplate, internal helpers естественны).
2. **Folder-module = Go-style peers** — все файлы папки объявляют
   одинаковое `module X` и share namespace. Этот pattern proven
   успешным в Go (самый высокий статистический LLM-success rate
   для backend кода). AI работает с файлами/символами, не whole-module.
3. **Иерархия через точки** — даёт намекающее имя в коде без
   рефлексии или magic-resolution. `module admin.users` либо
   single-file `admin/users.nv`, либо folder-module `admin/users/`
   (с одним или несколькими peer-файлами).
4. **Явные импорты** улучшают локальность контекста ([D10 AI-first](01-philosophy.md#d10)).
5. **Запрет циклов** — сильнее, чем в Rust (где `use` циклы разрешены
   через forward declaration), но проще для рассуждения.
6. **Module-level internal helpers** — `_helpers.nv` без `export`
   виден из всех peers того же folder-module, не извне. Это **главная
   missing feature** single-file модели — теперь работает естественно.

### Что отвергнуто

- **Wildcard import** — скрывает источник, ломает локальность.
- **Циклические импорты** — усложняют рассуждение, требуют forward
  declarations.
- **`module X { ... }`-блоки внутри файла** — нарушает «file/folder =
  один модуль».
- **`mod.rs`-style entry-marker** (Rust 2015) — двойственность файлов
  `mod.rs` vs `<name>.rs`; Rust 2018+ сам движется от mod.rs.
- **Name-mirror entry** (`admin/admin.nv`) — дублирование имени в пути;
  при folder rename нужен файл-rename. Лишний boilerplate.
- **`module.nv` entry-marker** — лишний boilerplate file, часто почти
  пустой. Peers (Go-style) не требуют entry.
- **Implicit `module` declaration** (Rust/Python style — derive from
  path) — менее AI-friendly: открыл файл, не видишь к чему принадлежит.
  Go preserves explicit `package <name>` именно для AI-friendliness
  even хотя имя derive'able из path.
- **`#include` или препроцессор** — отвергнуто.
- **`pub` + `use` (Rust-стиль)** — `use` занят для embed/delegation
  ([D39](02-types.md#d39)).
- **CamelCase для видимости** (Go) — мешает естественному именованию.
- **`public`/`private`/`protected`/`package`** (Java) — overkill.

### Связь

- [D5](#d5-видимость-только-export-или-приватно) — два уровня видимости.
- [D47](#d47-видимость-деклараций) — детальные правила.
- [D78](#d78-package-tooling-novatoml-novalock-registry-chain-workspace) —
  path enforcement (extended для folder-modules).
- [02-types.md → D39](02-types.md#d39) — `use` для embed/delegation
  (поэтому не `use` для модулей).
- [08-runtime.md → D26](08-runtime.md#d26) — prelude.

### Эволюция

- **rev-1** (2026-04-..): «Файл = модуль». Один файл — один module.
  Иерархия через точки. AI-friendly: open file = full module.
- **rev-2** (2026-05-12, Plan 42): добавлена folder-module variant
  (Go-style peers). Single-file модели продолжают работать без
  изменений. Backward-compatible.
- **rev-3** (2026-05-13, Plan 42): module declaration format =
  **`parent.X`** (parent folder + target name) для **обоих** случаев
  (single-file и folder-module). До rev-3 было «full path от source
  root» (`module std.encoding.hex`); стало «parent + target»
  (`module encoding.hex`). Свойства: всегда 2 segments, refactor
  safety (move → mismatch detected), consistent между single-file и
  folder-module. **Требует миграцию существующих std/* файлов** —
  одноразовая операция (язык не в проде, breaking change приемлем).
- **rev-3 enforcement bug fix** (2026-06-01): compiler ранее принимал
  И rev-3 И rev-1 legacy form **silently** (no warning), что hid'ило
  deviation от spec. Audit 2026-06-01 показал ~847 violators в
  corpus (43% nova_tests, 100% bench). Bug fix добавил deprecation
  warning **`W_D78_REV1_DEPRECATED`** + migration script
  `scripts/tools/d78_audit_migrate.py` с поддержкой `_test.nv` peer detection
  (правило F) и `internal/` (rev-3.1).
- **rev-3 strict removal `[M-D78-strict-removal]` ✅** (2026-06-01):
  после полной миграции corpus (~846 files в `nova_tests/`, `examples/`,
  `bench/`; включая переименование `plan100.3/` → `plan100_3/`) rev-1
  acceptance branch удалён из `check_module_path_with_kind`. rev-1 form
  теперь падает с `E_D78_MODULE_PATH_MISMATCH` (single hard error для
  любого несоответствия rev-3). Warning `W_D78_REV1_DEPRECATED` retired
  (на практике никогда не сработает). `ModulePathCheck::Rev1Deprecated`
  enum-variant kept как dead variant для ABI stability и potential
  per-package opt-in legacy mode в будущем.
- **rev-4** (2026-05-22, Plan 84): добавлены **относительные импорты**
  `./` / `../` — package-scoped (резолв от директории импортирующего
  файла, строго в пределах своего пакета; `../` за корень пакета →
  compile error). Bare-путь остаётся абсолютным — фича аддитивна.
- **rev-5 (✅ IMPLEMENTED, 2026-06-16)** — Plan 162+163 реализованы:
  - [Plan 162](../../docs/plans/162-rust-model-module-resolution.md) — переход
    резолвера на Rust-модель: межмодульные **циклы разрешаются** (D291),
    `TypeMethodMap` — глобальная карта методов (D286), политика extension-методов
    Rust-strict (D287), char-методы переехали в prelude, снят Ф.4-хардкод.
    Q-module-resolution-model → RESOLVED.
  - [Plan 163](../../docs/plans/163-import-export-glob-hygiene.md) — гигиена
    import/export: `E_REEXPORT_GLOB` (D288) + `E_IMPORT_GLOB` (D289),
    ~100 файлов мигрированы на `import X as X` / `import X.{a,b}`.
    Q-import-glob-hygiene → RESOLVED.

---

## D291. Module resolution — collect-signatures-first, lazy bodies; cross-module cycles allowed
<a name="current-d291"></a>
<!-- feature: modules; revised-by: -; revises: D29 -->

**Статус:** принято, реализовано ([Plan 162](../../docs/plans/162-rust-model-module-resolution.md) Ф.1+Ф.2, 2026-06-16).

**Контекст.** До Plan 162 резолвер был жадным: `import X` = inline-merge тел X прямо сейчас, рекурсивно. Любой цикл → stack overflow. Это породило хардкод Ф.4 (Plan 159) для char-методов и запрещало cycles между модулями.

**Решение.** Visited-set стал `HashMap<Vec<String>, Vec<String>>` (module_key → exported_names). При re-entry (цикл в DFS: `in_progress.contains(&module_key)`) — ранний `return Ok(())` вместо `Err("cycle detected")`. Декларации уже собраны к этому моменту; тела резолвятся lazily. Cross-module cycles разрешены (как peer-циклы в Plan 42 Rule D). **Amended Plan 42 Rule A** (cycle-detection заменена cycle-guard).

**Следствие.** Prelude/core.nv может импортировать std.unicode (цикл `prelude.core → std.unicode → std.collections.vec → prelude.core` → guard → Ok(())); char-методы теперь в prelude без stack overflow.

### Связь
- [D29](#d29-модули-и-импорты) rev-5 — данная запись амендит Rule A.
- [Plan 162](../../docs/plans/162-rust-model-module-resolution.md) Ф.1+Ф.2.
- [Plan 42](../../docs/plans/42-folder-modules.md) Rule D (peer-cycles, аналог).

---

## D286. TypeMethodMap — глобальная карта inherent-методов; вызов без import
<a name="current-d286"></a>
<!-- feature: modules; revised-by: -; revises: - -->

**Статус:** принято, реализовано ([Plan 162](../../docs/plans/162-rust-model-module-resolution.md) Ф.3, 2026-06-16).

**Контекст.** До Plan 162 метод `T @m()` из модуля M был доступен только если пользователь писал `import M`. Это противоречило Rust/Swift модели, где inherent-методы приезжают с типом.

**Решение.** `TypeCheckCtx` строит `type_method_map: HashMap<String, HashMap<String, Vec<Vec<String>>>>` — карту `type_name → method_name → [declaring_modules]`. При вызове `x.m()` (тип x = T): метод ищется в `type_method_map[T][m]`. Inherent-метод (declaring_module ∩ type_defining_modules[T] ≠ ∅) вызывается без import. Extension-метод (из другого модуля) — по политике D287.

**Следствие.** char Unicode-методы (is_alphabetic, is_whitespace, …) перенесены из `std/unicode/category.nv` в `std/prelude/core.nv` и стали inherent — вызываются без `import std.unicode`. `CHAR_UNICODE_METHOD_SELECTORS` + `needs_unicode_injection` удалены из компилятора.

### Связь
- [D29](#d29-модули-и-импорты), [D286](#d286-typemethodmap--глобальная-карта-inherent-методов-вызов-без-import).
- [Plan 162](../../docs/plans/162-rust-model-module-resolution.md) Ф.3+Ф.4.
- [D291](#d291-module-resolution--collect-signatures-first-lazy-bodies-cross-module-cycles-allowed) — фундамент (cycle-guard позволяет prelude импортировать unicode).

---

## D287. Extension method policy — Rust-strict: extension methods require explicit import
<a name="current-d287"></a>
<!-- feature: modules; revised-by: -; revises: - -->

**Статус:** принято, реализовано ([Plan 162](../../docs/plans/162-rust-model-module-resolution.md) Ф.5, 2026-06-16).

**Контекст.** «Методы едут с типом» (D286) рождает вопрос: что делать с extension-методами (метод на ЧУЖОМ типе из другого модуля)? Swift/Kotlin позволяют всем extension без import; Rust требует импорта trait.

**Решение.** **Rust-strict**: inherent (declaring_module ∈ type_defining_modules[T]) = без import; extension (другой модуль) = **требует явного import**. При нарушении — `E_EXTENSION_METHOD_NEEDS_IMPORT`. Реализован в `TypeCheckCtx::check_method_call` с `entry_imported_modules` (только entry-модуль user-кода; stdlib peer-файлы exempt).

**Обоснование.** Защита от «spooky methods» (непредсказуемый источник метода при поиске по всем зависимостям). Ambiguity (два extension-`foo` на один тип) = явная ошибка (Q-module-resolution-model resolved). char методы не требуют import, потому что переехали в prelude → стали inherent, а не потому что std особенный.

### Связь
- [D286](#d286-typemethodmap--глобальная-карта-inherent-методов-вызов-без-import) — inherent vs extension различие.
- [Plan 162](../../docs/plans/162-rust-model-module-resolution.md) Ф.5.
- Q-module-resolution-model → RESOLVED (2026-06-16): Rust-strict выбран.

---

## D288. E_REEXPORT_GLOB — whole-module export import forbidden
<a name="current-d288"></a>
<!-- feature: modules; revised-by: -; revises: D29 -->

**Статус:** принято, реализовано ([Plan 163](../../docs/plans/163-import-export-glob-hygiene.md) Ф.1, 2026-06-16).

**Контекст.** `export import m` без `.{}` — barrel re-export: неконтролируемый публичный API наружу (скрытая поверхность, semver-ломкость). В коде все 39 `export import` уже именованные, но грамматика whole-форму допускала.

**Решение.** Диагностика `E_REEXPORT_GLOB` в `check_module` (`compiler-codegen/src/types/mod.rs`): для каждого `Import` с `is_export=true && items=None && alias=None` → ошибка с hint «используйте `export import m.{name1, name2}`». **Нулевая миграция** — в corpus'е таких не было.

### Связь
- [D29](#d29-модули-и-импорты) — re-export синтаксис.
- [Plan 163](../../docs/plans/163-import-export-glob-hygiene.md) Ф.1.
- [D289](#d289-e_import_glob-или-qualified-namespace-выбор-a) — симметричный запрет для bare import.

---

## D289. `import m` — last-segment qualified namespace (option b amend)
<a name="current-d289"></a>
<!-- feature: modules; revised-by: -; revises: D29 -->

**Статус:** принято, реализовано V1 (option a: запрет E_IMPORT_GLOB, Plan 163, 2026-06-16); **AMENDED** (option b: last-segment qualified namespace, 2026-06-16).

**Контекст.** `import m` без `.{}` и без `as alias`. Два варианта: (a) запрет E_IMPORT_GLOB; (b) переопределить в qualified namespace — `import vec_iter` вводит имя `vec_iter` в scope, доступ только через `vec_iter.Foo`.

**Решение V1 (option a, Plan 163).** `E_IMPORT_GLOB` запрет. ~100 файлов мигрированы на `import X as X`.

**Amend (option b, 2026-06-16).** `E_IMPORT_GLOB` **убран**. `import m` без `as` легален — последний сегмент пути становится именем в scope (уже реализовано в `imported_modules` Plan 81 Ф.2: `path.last()` вставляется безусловно). Это вариант (b) — Go/Python-стиль, без «as-шума». `import vec_iter` = `vec_iter.EnumerateIter`, `import std.collections.vec_iter` = `vec_iter.EnumerateIter`. Prelude auto-imports по-прежнему освобождены.

**E_REDUNDANT_IMPORT_ALIAS (новый).** `import a.b.YYY as YYY` (alias == last segment) → `E_REDUNDANT_IMPORT_ALIAS`: alias совпадает с default-именем, писать `import a.b.YYY`. Условие: `alias.is_some() && items.is_none() && alias == path.last()`. ~123 файла мигрированы `import X as X` → `import X`.

**Обоснование amend.** `imported_modules` уже хранит `path.last()` безусловно (Plan 81 Ф.2). Убрать `E_IMPORT_GLOB` — это признать уже реализованную семантику. `import X as X` = явный verbal noise без пользы. Запрет вынуждает писать шум там, где язык уже понимает `import X`.

### Связь
- [D288](#d288-e_reexport_glob--whole-module-export-import-forbidden) — симметричный для re-export (остаётся в силе).
- [Plan 163](../../docs/plans/163-import-export-glob-hygiene.md) Ф.2+Ф.3 (V1) + Amend (option b, 2026-06-16).
- Q-import-glob-hygiene → RESOLVED 2026-06-16: вариант (b) (amend от option a).

## D479. Две записи одного элемента разрешаются одинаково, и отказ называет первый неразрешившийся сегмент (2026-09-18)
<a name="current-d479"></a>
<!-- feature: modules; revised-by: -; revises: - -->

**Статус:** принято (решение владельца 2026-09-18; поднято окном Карины при разборе
строки реестра №1150, номер выдан интегратором).

### Задача

Один и тот же элемент можно назвать двумя записями, и обе законны:

```nova
import path.mod.{Pointt}
ro a = Pointt.MAX            // через селективный импорт (D29)

import path.mod
ro b = mod.Pointt.MAX        // через qualified namespace (D289)
```

Нормы, говорящей, что `Pointt` и `mod.Pointt` — ОДИН элемент, в спеке не было. Следствие
измерено на живом носителе: дверь `novac`, судившая ГОЛОВУ пути, для первой записи
спрашивала про `Pointt`, а для второй — про `mod`, то есть задавала РАЗНЫЕ вопросы об
одном элементе и могла дать разные диагностики на одну и ту же ошибку.

**Класс:** одна сущность, две записи, и ничто не обязывает их отвечать одинаково.

### Решение — нормируется НАБЛЮДАЕМОЕ

**1. Тождество.** Обе записи разрешаются в ОДНУ декларацию. Наблюдаемое тождество, и
проверяется оно тремя равенствами, а не чтением устройства:

- одинаковый результат разрешения (тот же элемент);
- одинаковый НАБОР диагностик (не «похожий» — тот же);
- одинаковый ТЕКСТ отказа для обеих записей.

Форма записи — свойство ТЕКСТА программы, а не её смысла; всё, что различает две записи
для пользователя, есть дефект.

**2. Отказ называет ПЕРВЫЙ неразрешившийся сегмент** и не называет последующие. Если
`mod` не разрешился — речь о `mod`, и о `Pointt` говорить нечего: его не в чем искать.
Если `mod` разрешился, а `Pointt` нет — речь о `Pointt`, и имя модуля в сообщении
уместно лишь как адрес поиска.

**Почему второе правило стоит в ЭТОМ блоке, а не в своём:** оно есть следствие первого.
Как только две записи обязаны отвечать одинаково, вопрос «о чём говорит отказ» перестаёт
быть свободным: сегменты у записей разные, и одинаковым ответ будет только тогда, когда
он привязан к ПЕРВОМУ несостоявшемуся шагу разрешения, а не к позиции в тексте.

### Обоснование

Наш способ добиться этого — ОДНА дверь разрешения пути; две двери к одному корню
расходятся на первой же правке (274.4, и там же измерено, как это выглядит). Но способ
намеренно оставлен ЗДЕСЬ, а не в норме: норма обязана пережить переписывание резолвера,
а требование «одна дверь» связало бы руки без выгоды для пользователя.

Доноры: rustc — путь резолвится в `Res::Def(def_id)`, и `use`-псевдоним не создаёт второй
сущности; Go — `pkg.Name` и импортированное имя указывают на один объект.

### Приёмка

Негативная фикстура на КАЖДУЮ из двух записей, а не на одну: норма о тождестве двух форм,
доказанная на одной из них, не доказана вовсе — тот же класс, на котором сгорел фикс
№1147 (починку проверили на том носителе, на котором делали, а второй остался нетронут).

Четыре клетки: (1) обе записи с ВЕРНЫМИ именами — приняты, результат один; (2) опечатка в
ГОЛОВЕ — отказ называет голову, в обеих записях; (3) опечатка в СРЕДНЕМ сегменте
(`mod.Pointt` при верном `mod`) — отказ называет тип, а не модуль; (4) сравнение ТЕКСТОВ
отказа для двух записей одной и той же ошибки — тексты совпадают.

### Связь

- [D29](#d29-модули-и-импорты) — селективная форма импорта.
- [D289](#d289-import-m--last-segment-qualified-namespace-option-b-amend) — `import m`
  связывает последний сегмент как namespace; без него второй записи не существовало бы.
- [D381](08-runtime.md#d381) — DEF/REF-резолюция имени типа для C-манглинга: смежное
  тождество (какой модуль ОБЪЯВИЛ имя), не заменяющее это.
- Реестр 221.1 №1150 — носитель, на котором расхождение стало видимым.

---

## D292. ModuleSigTable — two-pass resolver (collect_all_signatures + inline-merge)

**Статус:** принято, реализовано ([Plan 162.1](../../docs/plans/162.1-resolver-split-lazy-bodies.md), 2026-06-16).

**Контекст.** Plan 162 Ф.1 добавил cycle guard в `resolve_imports_inline`, но резолвер по-прежнему жадный: любой `import X` сразу inline-merge'ит X (включая тела функций). `TypeCheckCtx` строился только из merge'нутых `module.items` — без знания о сигнатурах транзитивно-достижимых, но ещё не merge'нутых модулей.

**Решение.** Двухпроходная инфраструктура:

1. **`collect_all_signatures(entry_path, ...) → ModuleSigTable`** — рекурсивно обходит транзитивные импорты entry; парсит каждый файл; собирает только декларации (`Item::Type`, `Item::Fn` сигнатуры, `Item::Const`) без тел. Использует `visited/in_progress` guard (Plan 162 Ф.1). Никакого typecheck тел.

2. **`TypeCheckCtx.sig_table: ModuleSigTable`** — поле, дополняющее `module.items` знанием о cross-module типах и функциях. Доступно через `build_with_sig_table(module, sig_table)`. Дефолтный `build(module)` инициализирует пустую таблицу — backward compat, нет I/O.

3. **`is_known_type(name) → bool`** и **`is_known_fn(name) → bool`** на `TypeCheckCtx` — проверяют как локальные таблицы (`self.types` / `self.fn_decls`), так и `sig_table` через `find_type_modules` / `find_fn_modules`.

**Структуры данных:**

```
FnSig          { name: String, params: Vec<ParamSig>, ret: TypeRef, effects: Vec<String> }
ModuleSignatures { types: Vec<TypeDecl>, fns: Vec<FnSig>, consts: Vec<ConstDecl>, module_name: Vec<String> }
ModuleSigTable   { modules: HashMap<Vec<String>, ModuleSignatures> }
```

**Семантика:** `sig_table` — дополнительный источник истины для cross-module типов/функций; не заменяет inline-merge для тел (backward compat 100%); используется `verify_impl_protocols` и будущими вызовами в Ф.3+.

**Перф-стоимость:** collect_all_signatures overhead **~1.5%** vs baseline (в рамках критерия ≤10%).

### Связь
- [D291](#d291-module-resolution--collect-signatures-first-lazy-bodies-cross-module-cycles-allowed) — архитектурный принцип collect-signatures-first.
- [Plan 162.1](../../docs/plans/162.1-resolver-split-lazy-bodies.md) — реализация.
- [Plan 162](../../docs/plans/162-rust-model-module-resolution.md) Ф.1 — родительский план.

---

## D293. sig_table compile-path wiring — collect_all_signatures + is_known_fn в продакшн-пути

**Статус:** принято, реализовано ([Plan 162.2](../../docs/plans/162.2-sig-table-wiring.md), 2026-06-16).

**Контекст.** Plan 162.1 (D292) создал инфраструктуру `ModuleSigTable` + `collect_all_signatures()` + `is_known_fn()`, но они не были подключены к продакшн compile path: `TypeCheckCtx::build()` использовал пустую `ModuleSigTable::new()`, а `is_known_fn()` была помечена `#[allow(dead_code)]`.

**Решение.** Замкнуть two-pass resolver в продакшн compile path:

1. **`collect_all_signatures()` вызывается до `TypeCheckCtx`** — в точке сборки `TypeCheckCtx` (`build` call site в `nova-cli/src/main.rs` или `compiler-codegen/src/main.rs`) теперь сначала вызывается `collect_all_signatures(entry_path, lib_paths, ...)` → `ModuleSigTable`, затем `TypeCheckCtx::build_with_sig_table(module, sig_table)`. Fallback: если `collect_all_signatures` возвращает `Err` — используется `ModuleSigTable::new()` (backward compat).

2. **`is_known_fn()` — живой код в fn call resolution** — в `types/mod.rs` в месте резолва вызова функции добавлен fallback: если локальный lookup не находит имя → `self.is_known_fn(name)` проверяет `sig_table`. Убран `#[allow(dead_code)]`. Смысл: cross-module fn из транзитивных импортов не вызывает false-negative ошибку.

**Следствие.** Two-pass resolver замкнут: сигнатуры всех транзитивно-достижимых модулей собраны до typecheck тел. `TypeCheckCtx` видит cross-module функции через `sig_table` даже если соответствующий модуль ещё не inline-merge'нут.

**Перф-стоимость:** overhead `collect_all_signatures` ≤15% vs baseline (пустая sig_table). Фактически — порядка ~1.5% (согласно D292).

### Связь
- [D291](#d291-module-resolution--collect-signatures-first-lazy-bodies-cross-module-cycles-allowed) — архитектурный принцип.
- [D292](#d292-modulesigtable--two-pass-resolver-collect_all_signatures--inline-merge) — инфраструктура (ModuleSigTable).
- [Plan 162.2](../../docs/plans/162.2-sig-table-wiring.md) — реализация.

---

## D47. Видимость деклараций
<a name="current-d47"></a>
<!-- feature: modules; revised-by: -; revises: D5 -->

### Что
**`export`** перед декларацией = публичная. **Без `export`** =
приватная для модуля. Применяется единообразно к типам, функциям,
методам, константам и протоколам. Поля record/tuple — публичны
по умолчанию (см. ниже); per-field visibility через `priv` keyword
(Plan 124, D220).

> **2026-06-02 amend.** Convention `_prefix` для conventionally-private
> полей **отменена**. Заменена на compile-time `priv` field modifier
> (Plan 124 / D220). Empirical validation: kubernetes production code
> 59% public / 41% private fields (см.
> [docs/dev/research/06-field-visibility-go-kubernetes.md](../../docs/dev/research/06-field-visibility-go-kubernetes.md)).
> Public-default подтверждён данными для API surface (92% public);
> `priv` keyword добавляет compile-time enforcement для ~10% полей
> требующих encapsulation.

### Правило

```nova
module account

// ── Типы ──────────────────────────────────────────────────────────
export type Account {                    // публичный тип
    ro owner str                         // публичное (default)
    balance money                        // публичное (default)
    priv id u64                          // приватное — compile-time enforced
}

type InternalState {                     // приватный тип
    pending_ops []Op                     // публичное в module scope, type сам приватный
}

// ── Константы ─────────────────────────────────────────────────────
export const ACCOUNT_MIN_BALANCE money = 0
const INTERNAL_TIMEOUT_MS int = 5_000    // приватная по umolчанию (без export)

// ── Static-функции и конструкторы ─────────────────────────────────
export fn Account.new(owner str) -> Account =>
    Account { owner, balance: money.zero, id: gen_id() }   // priv id доступен в type-method

fn Account.from_db_row(row DbRow) Fail -> Account => ...   // приватная

// ── Методы инстанса ───────────────────────────────────────────────
export fn Account @balance() => @balance                   // публичный
export fn Account mut @deposit(amount money) Fail {        // публичный
    @validate_amount(amount)
    @balance += amount
}

fn Account @validate_amount(amount money) Fail =>          // приватный
    if amount <= 0 || amount >= money.MAX { throw InvalidAmount }

// ── Протоколы ─────────────────────────────────────────────────────
export type Hash protocol {
    @hash() -> u64
    @equal(other Self) -> bool
}

type InternalIter[T] protocol {            // приватный protocol (без export)
    mut @next() -> Option[T]
}
```

#### Видимость полей record/tuple

**Default = public** для всех полей `export`-типа. Per-field
override через `priv` keyword (Plan 124 / D220):

```nova
export type Account {
    ro owner str             // публичное (default)
    balance money            // публичное (default)
    priv id u64              // приватное — compile-time enforced
    priv mut cache Cache     // приватное mutable
}
```

`priv` field — accessible **только из методов own type'а** (instance
`fn Account @method()` + static `fn Account.factory(...)`). Read/write/
init via record literal/pattern destructure outside type → compile-time
error (E_PRIV_FIELD_*).

**Tuple form** (D215): `priv` per-field в named tuples:
```nova
export type Secret(priv key str, priv mut salt []u8)
```

**Type-level default flip** (Plan 124 V2): `type X priv { ... }` —
fields default = priv, opt-in `pub` для public override. Для invariant-
heavy types где majority of fields should be private:

```nova
export type Account priv {
    pub ro name str          // explicit pub override
    mut money f64            // default = priv
    cache Cache              // default = priv
}
```

**Для функций/методов видимость двухуровневая** через `export`/без —
третьего «совсем-приватного» уровня нет:

```nova
export fn public_op(...) => ...       ✅ публичная
fn private_helper(...) => ...         ✅ приватная для модуля
```

#### Метод приватного типа

Если тип приватный (`type X` без `export`), все его методы фактически
**недоступны снаружи модуля**, даже если помечены `export`:

```nova
type InternalState { ... }

export fn InternalState @do_thing() => ...   // export бесполезен — тип приватный
```

Компилятор выдаёт **предупреждение** «`export` method on non-exported
type — visibility limited to module».

#### Re-export через `export import`

См. [D29](#d29-модули-и-импорты) — модуль может re-export'ить чужие
декларации:

```nova
module my_lib

export import std.time.duration.{Duration}   // реэкспорт по именам; модуль целиком — E_REEXPORT_GLOB (D288)
import std.internal_helpers             // только внутри my_lib
```

### Почему

1. **Один keyword `export`** работает для всех видов деклараций — type,
   fn, const, protocol, метод. Учить нечего.
2. **Default приватный** соответствует трендам современных языков
   (Rust, Swift, Java/C# для классов). Безопасно по умолчанию.
3. **`priv` field modifier** (Plan 124 / D220, 2026-06-02) для
   per-field encapsulation — compile-time enforced. Default field
   visibility = public (validated empirically — kubernetes 92% public
   в API surface). Заменяет ранее использовавшуюся convention `_prefix`
   (deprecated).
4. **Постепенная эволюция:** type-level default flip через
   `type X priv { ... }` syntax (Plan 124 V2) для invariant-heavy
   types где majority of fields private; opt-in без breaking changes.

### Что отвергнуто

- **Per-field `export`** keyword — многословно для polymorphic
  position; Plan 124 использует `priv` keyword для field-level
  privacy.
- **`private` keyword** — Java-стиль, конфликтует с философией Nova
  «явно публичное». Plan 124 использует короткое `priv` —
  symmetric с `pub`.
- **Видимость по регистру** (Go-стиль `Capital = public`) — Nova
  использует разные conventions для разных уровней
  ([03-syntax.md → D30](03-syntax.md#d30)).
- **`_prefix` для полей как «приватные-по-договору»** — *отменено
  2026-06-02* (Plan 124 / D220). Replaced by compile-time `priv`
  keyword.
- **`_prefix` для функций как «третий уровень»** — нет, видимость
  двухуровневая.

### Сравнение с другими языками

| Язык | Default | Public marker | Field-level visibility |
|---|---|---|---|
| **Nova** | private (модуль) | `export` | public-default; `priv` per-field (Plan 124 D220) |
| **Rust** | private | `pub` | per-field `pub` |
| **Go** | regex-based | Capital letter | то же |
| **Swift** | internal | `public`/`private`/`fileprivate` | per-field |
| **Kotlin** | public | `private`/`internal` | per-field |
| **Java** | package-private | `public`/`private` | per-field |
| **Python** | public | — | `_prefix` convention |
| **OCaml** | через signature | в `.mli` файле | через signature |

Nova для top-level ближе всего к **Rust** (private-default, opt-in
public). Для field-level — публичные default + `priv` opt-in
(industry data-driven choice, см.
[docs/dev/research/06-field-visibility-go-kubernetes.md](../../docs/dev/research/06-field-visibility-go-kubernetes.md)).

### Связь

- [D5](#d5-видимость-только-export-или-приватно) — базовое решение.
- [D29](#d29-модули-и-импорты) — модули, re-export.
- [03-syntax.md → D30](03-syntax.md#d30) — naming правила.
- [03-syntax.md → D35](03-syntax.md#d35) — методы получают тот же
  `export`-механизм.
- [02-types.md → D42](02-types.md#d42) — `export protocol X` делает
  контракт публичным.
- **Plan 124 / D220** — `priv` field modifier (per-field visibility).

### Цена

1. **Convention `_prefix` не enforced** — опытные программисты
   напомнят друг другу в code review. Linter может предупреждать.
2. **Будущее расширение** — если потребуется per-field enforcement,
   добавим `export` для полей. Не break.
3. **Документация** — нужно зафиксировать convention в стайл-гайде,
   чтобы не было сюрприза «почему `_balance` всё-таки доступен
   снаружи».

> **Амендмент 2026-10-01 (решение владельца; вопрос облачной сессии `p274-carina-sweep`).** Приватный тип в публичной сигнатуре или поле — **ошибка компиляции** `E_PRIVATE_TYPE_IN_PUBLIC`. Экспортированная функция, метод, константа, протокол, а также публичное поле экспортированной записи не могут называть в своём типе (параметр, результат, поле, аргумент обобщения) тип, который модуль не экспортирует: чужой модуль получил бы значение типа, которого не может назвать. Лечится `export` у типа либо сужением видимости декларации. Донор — Rust `E0446` (private type in public interface). До этого амендмента D47 о форме молчал, и оракул её пропускал (реестр 221.1 — строка оракула).

---

## D78. Package tooling: `nova.toml`, `nova.lock`, registry chain, workspace
<a name="current-d78"></a>
<!-- feature: modules; revised-by: D420; revises: - -->

### Что
Манифест проекта `nova.toml` (TOML), lockfile `nova.lock`, цепочка
реестров пакетов с поддержкой private mirror'ов / proxy для closed
networks, SAT-resolution алгоритм, workspace для monorepo, опциональный
prelude opt-out.

### Правило

#### Манифест проекта — `nova.toml`

Минимальные обязательные поля: `name`, `version`. Всё остальное —
опционально.

```toml
[package]
name = "my-project"                        # snake_case (D30)
version = "0.1.0"                           # semver, std.semver
nova-version = "0.5"                        # минимальная версия Nova
authors = ["Alice <alice@example.com>"]     # опционально
description = "Один абзац про что"           # опционально
license = "MIT OR Apache-2.0"               # SPDX
repository = "https://github.com/..."       # опционально

[[bin]]                                     # опционально, для каждого бинаря
name = "my-tool"
path = "src/my_tool.nv"                     # от корня пакета; весь `.nv` — в `src/` (амендмент Plan 195 ниже)

[dependencies]
serde = "1.2"                               # из реестра, semver-range
internal = { path = "../internal" }         # local dependency
foo = { git = "https://github.com/...", tag = "v1.0" }  # git

[dev-dependencies]
test-utils = "0.1"                          # только для тестов

[workspace]                                  # опционально, monorepo
members = ["server", "client", "common"]

[features]                                   # опционально, conditional compilation
default = ["std"]
std = []
realtime = []
```

`[[bin]]` — TOML array of tables (двойные скобки) — позволяет
несколько бинарей в одном пакете. Каждое появление `[[bin]]` —
новый элемент массива.

Пакет **по умолчанию — библиотека**: его `export`-декларации
импортируемы другими пакетами без какой-либо `[lib]`-секции. `[[bin]]`
объявляет бинарные точки входа. Пакет может быть библиотекой и иметь
бинари одновременно.

#### Source root — корень пакета

Source root (корень для резолвинга путей module ↔ file) — директория,
определяемая ключом `[lib] src` в `nova.toml` пакета; при отсутствии ключа
(или `src = "."`) — **сам корень пакета** (директория с `nova.toml`).

> **Амендмент (Plan 195, владелец 2026-07-10) — `src/` канонизирован.**
> Прежнее решение 2026-05-22 («отдельной `src/` и `[lib] src` нет, убраны»)
> **отменено**. Канон пакета: `nova.toml` (+ `README`/`LICENSE` + `native/`
> для native-backed) в корне, весь `.nv` — в `src/` (как Rust/npm/Python/Zig).
> Механизм `[lib] src = "src"` — не legacy-совместимость, а **стандартная
> раскладка** для новых пакетов (эталон — `nova-tls`). `std` переведён на
> этот канон тем же заходом (`std/nova.toml`: `[lib] src = "src"`,
> `std/src/**` — 314 файлов, module-path НЕ изменился: `std/src/encoding/
> base64.nv` по-прежнему объявляет `module std.encoding.base64`). Плоская
> раскладка (`src = "."`) остаётся легальной (мелкие/сгенерированные
> пакеты), но не рекомендуется для новых пакетов.

`module admin.audit` ↔ `<package-source-root>/admin/audit.nv` (для пакета
без `[lib] src` это то же самое, что `<package-root>/admin/audit.nv`).

Резолвер сканирует `.nv`-файлы от корня пакета, **исключая** служебные
директории: `target/`, `.git/`, `.nova-cache/` и скрытые (`.`-префикс).
Не-`.nv` директории (`assets/`, `docs/`, …) модулями не являются —
резолвер видит модулем только директорию с `.nv`, поэтому отдельный
«забор» source-кода не нужен.

`.nv`-файлы, которые **не** должны попадать в библиотечный граф,
объявляются явно: бинарные точки входа — через `[[bin]]`; тест-онли
файлы — суффиксом `_test.nv` (D29, исключаются из release-сборки).

> **Амендмент (Plan 223, владелец 2026-07-23) — `src/` невидим ВЕЗДЕ (D78
> rev-5).** Plan 195 (выше) канонизировал `src/` в **манифест-режиме**
> (`[lib] src = "src"` — `nova-http` объявляет `module http.server`, слово
> `src` в module-path не участвует), но это оставляло асимметрию: приложение
> БЕЗ собственного `[lib] src` (напр. демо/example-программа, чей ближайший
> предок-манифест резолвит плоский корень — `[lib] src = "."` или ключ
> отсутствует), нарочно разложенное по канону `<root>/src/{main.nv,app/…}`
> (как Rust/npm/Python/Zig), теряло симметрию: `src` **протекал** в
> декларацию как обычная папка (`<root>/src/main.nv` → `module src.main`,
> `<root>/src/app/*.nv` → `module src.app`) — раскладка-канон, но имя
> зарезервированного каталога видно снаружи, чего нет у манифест-режима.
> Решение владельца: **одно правило без исключений — «`src/` невидим
> ВЕЗДЕ»**, слово `src` остаётся только на диске (никогда в module path),
> симметрично для пакета (манифест) И приложения (entry-файл без
> собственного `[lib] src`, где `src` встречается на пути ниже уже
> выведенного корня).
>
> **Правило (rev-5):**
> 1. Если путь от уже выведенного `source_root` (манифест-режим — уже
>    учитывает `[lib] src`, если задан; entry-режим без манифеста или с
>    плоским `[lib] src = "."` — сам этот корень) до entry-файла проходит
>    через каталог, буквально названный `src`, — **первый** (ближайший к
>    корню) такой каталог становится ЭФФЕКТИВНЫМ корнем модулей для этого
>    файла (и всех его folder-module-соседей); сегмент `src` НИКОГДА не
>    входит в module path. Пример (флагман-агрегатор, `examples/`-пакет с
>    `[lib] src = "."`): `examples/flagship/aggregator/src/main.nv` →
>    `module main` (не `src.main`, не `examples.flagship.aggregator.src.main`);
>    `src/app/*.nv` → `module app`; `src/api/*.nv` → `module api`;
>    `src/domain/domain.nv` → `module domain`. Отсутствие имени
>    пакета/владельца в этих декларациях — сознательное следствие: у entry-
>    приложения нет отдельного library-имени, ради которого стоило бы
>    добавлять сегмент (симметрично тому, как манифест-режим уже не
>    добавляет `http.src.server`, а прямо `http.server`).
>
>    **↑ ЭТОТ АБЗАЦ ОТОЗВАН — D78 rev-6 (ниже, план 267).** Сброшенный
>    корень ПОЛУЧАЕТ имя — имя папки-владельца: `module aggregator`,
>    `module aggregator.app`. Читайте rev-6; здесь текст оставлен, чтобы
>    видеть, от чего отошли, и почему: безымянный корень делал приложение
>    особым случаем языка и разваливал соседние файлы на отдельные модули
>    (реестр 221.1 №564, №531).
> 2. Entry-файл ВНЕ `src/` (путь от `source_root` до файла НЕ проходит через
>    каталог `src`) — поведение не меняется (вывод корня как раньше, полностью
>    byte-identical).
> 3. `src` — зарезервированное имя module-каталога ВНУТРИ уже установленного
>    `source_root`: если после применения правила 1 (или уже в манифест-
>    режиме, где `[lib] src` сам относит `source_root` в `src/`) на пути к
>    файлу встречается ЕЩЁ ОДИН каталог `src` — compile error
>    `E_MODULE_DIR_SRC_RESERVED` (`src/src/` делало бы правило 1
>    неоднозначным — какой из двух `src/` считать корнем). Симметрично
>    обоим режимам.
> 4. Манифест-режим с нетривиальным `[lib] src` (`nova-http`, `std`, …) не
>    меняется — `source_root` уже указывает НА `src/`, поведение вне этого
>    каталога прежнее; правило 1 применяется лишь если каталог `src`
>    встретится ЕЩЁ РАЗ глубже (см. правило 3).
> 5. Path/module enforcement (ниже) генерирует suggestion без сегмента
>    `src` — согласовано с правилом 1 (suggestion никогда не предлагает имя,
>    в которое `src` протекает как обычный сегмент).
>
> Язык-меняющее (резолюция модулей путём file path ↔ module name) — правило
> реализовано в том же слиянии, что и этот амендмент (`compiler-codegen/src/
> manifest.rs::apply_src_transparency` + `expected_module_path_rev3`'s
> `bare`-режим).

#### Path / module enforcement

Компилятор **обязан** проверить соответствие пути файла и имени модуля.
Несоответствие — **compile error с suggestion**:

```
error: module declaration does not match file path
  in app/audit/main.nv:1:1
  │
  1 │ module admin.audit
  │ ^^^^^^^^^^^^^^^^^^ this declares `admin.audit`
  │
  expected one of:
  - move file to: app/admin/audit.nv (preserve module name)
  - rename module to: audit.main (match current path)
```

Это AI-friendly: LLM получает не просто ошибку, а конкретное действие.

#### Root peers — `.nv`-файлы прямо в source root (амендмент D78 rev-4, Plan 202, 2026-07-13)

**Что.** `.nv`-файлы, лежащие ПРЯМО в source root пакета (без
промежуточной папки), МОГУТ объявлять **однoсегментную** декларацию
`module <package>` — peers корневого модуля пакета (аналог Rust `lib.rs`).
Легально ДОПОЛНИТЕЛЬНО к существующей независимой форме
`module <package>.<stem>` (rev-3, back-compat) — оба варианта могут
сосуществовать в одном source root («смешанный корень», см. ниже).

**Зачем.** Устраняет системный статтер: пакет с одним доменным модулем,
названным как сам пакет, — самый частый форм-фактор пакета в любой
экосистеме — раньше был вынужден заводить папку-обёртку с именем пакета
ради «одного модуля из многих файлов». Живой пример — nova-tls
(`[package] name = "tls"`): `src/tls/{client,server,stream}.nv` были
вынуждены объявлять `module tls.tls` (parent = имя папки `tls`, target =
сама папка `tls`), потребитель писал `import tls.tls.{TlsStream}`. После
root peers файлы переезжают на уровень выше — `src/{client,server,
stream}.nv`, декларация `module tls`, потребитель пишет
`import tls.{TlsStream}` — ровно как `lib.rs` у Cargo. Форма 2
(«collapse», одна папка с именем пакета схлопывается) отдельно не
вводится — root peers как единственное правило проще и покрывает тот же
случай.

**Правило.**
- Root-peer файл — `.nv` файл, чей родитель == `source_root` пакета
  (директория `nova.toml`, либо `[lib] src`, если задан), объявляющий
  `module <package_name>` (декларация = имя пакета, один сегмент).
- Все root-peer файлы одного пакета — peers друг другу: делят namespace
  БЕЗ import между собой (Rule C, как обычные folder-module peers).
- **Импорт.** Внутри своего пакета независимый файл того же source root
  обращается к root peers через `import <package_name>.{Names}` (голое
  имя пакета — один сегмент). Из другого пакета (через `[dependencies]`)
  — `import <dep_name>.{Names}`, тот же однoсегментный вид: это и решает
  статтер `tls.tls` для nova-tls — `import tls.{TlsStream}` вместо
  `import tls.tls.{TlsStream}`.
- **Смешанный корень — явно допустим.** В одном source root ОДНОВРЕМЕННО
  могут жить root-peer файлы (`module tls`) и независимые single-file
  модули (`module tls.util`) — декларация = бит членства, ровно как
  внутри любой обычной папки (см. «Модуль — файл или папка» выше).
  Независимый файл того же source root, объявивший `<package>.<stem>`,
  остаётся легальным (back-compat — существующие пакеты не ломаются).
- Root peers применяются ТОЛЬКО к прямым детям source root; вложенные
  папки продолжают работать по обычному rev-3 правилу `parent.target`
  (root peers не «протекают» вглубь дерева — `src/x509/cert.nv` не
  становится root-peer-eligible).

**Диагностика.** Неверная декларация в файле, лежащем прямо в source
root, — по-прежнему `E_D78_MODULE_PATH_MISMATCH` (сообщение теперь
перечисляет rev-3, rev-1 legacy И rev-4 root-peer ожидаемые формы; ни
одна не совпала — та же hard-error семантика, что и раньше).

#### Виртуальный корень: `src/` сбрасывает имя пакета (амендмент D78 rev-6, план 267, владелец 2026-08-10)

**Одной строкой.** Корень исходников — либо сам пакет, либо его папка
`src`. Слово `src` в имя модуля не входит НИКОГДА. Имя модуля = имя корня
+ папки по пути от корня; файлы прямо в корне — один модуль с именем
корня.

**Что меняется по сравнению с rev-5.** rev-5 объявил `src/` невидимым, но
оставил открытым вопрос, КАК ЗОВЁТСЯ то, что лежит в сдвинутом корне.
Фактический ответ rev-5 («никак»: `package_name` становился пустым, и
каждый файл судился как одиночный модуль по имени своего файла) породил
две беды сразу.

Первая — приложение оказалось особым случаем языка. У библиотеки
`nova-http` корень зовётся `http`, вложенное — `http.server`; у
приложения корень не звался никак, а вложенное было голым `app`. Одно и
то же дерево папок читалось двумя разными правилами в зависимости от
того, есть ли у пакета манифест.

Вторая — и она стоила нам двух дефектов — соседние файлы приложения
перестали быть одним модулем. Флагман `examples/flagship/http_proxy_chain/src/`
состоит из шести файлов, которые пользуются типами друг друга без
импортов (`ConnectFailed` объявлен в `upstream.nv`, применён в
`upstream_socks5.nv`). `nova build` их собирал — он проверяет декларацию
ТОЛЬКО у entry-файла. `nova check` на каталоге краснел на каждом
(реестр 221.1 №564), а языковой сервер писал `unknown type ConnectFailed`
на верном коде (№531, третья причина). Один корень: одиночный путь
проверки не восстанавливал реальную единицу компиляции.

**Правило rev-6.**

1. **Значение `[lib] src` — только `"."` или `"src"`.** Любое другое —
   ошибка чтения манифеста `E_MANIFEST_SRC_VALUE`, hard error. Проверяет
   КОМПИЛЯТОР при разборе манифеста, не страж-скрипт: чужой пакет
   приезжает зависимостью и стражей у нас не спрашивает. Сверено по
   факту: во всех репозиториях 2055 манифестов, значений ровно два —
   `"."` (1956) и `"src"` (99); третьего не написал никто, миграция
   нулевая.

2. **Папка, буквально названная `src`, сбрасывает корень** — где бы она
   ни лежала (это и есть rev-5). Новое: **сброшенный корень получает
   имя** — имя папки, которая владеет `src`.
   `examples/flagship/http_proxy_chain/src/` → корень зовётся
   `http_proxy_chain`.

3. **Файлы прямо в сброшенном корне — root peers этого корня** (rev-4,
   слово в слово, только имя пакета берётся с диска, а не из манифеста):
   все объявляют `module http_proxy_chain`, делят namespace без импортов
   между собой.

4. **Вложенные папки получают префикс корня**, как у любого пакета:
   `src/app/*.nv` → `module http_proxy_chain.app`,
   `src/app/dns/*.nv` → `module http_proxy_chain.app.dns`.

**Что отзывается.** Пример rev-5 «`examples/flagship/aggregator/src/main.nv`
→ `module main`; `src/app/*.nv` → `module app`» — ОТОЗВАН. Правильно:
`module aggregator` и `module aggregator.app`. В `main` не было принципа:
это было имя файла `main.nv`, случайно совпавшее с гошным `package main`,
и обобщалось оно скверно — у каждого приложения корневые файлы звались бы
одинаково, а уникальности имён нет.

**Граница соглашения — названа явно, чтобы её не искали.** Вложенное
приложение без собственного манифеста может назвать корень только `src`.
Назовёт `source` — слово войдёт в имя модуля. Это не дефект: без
манифеста угадывать нечего, а с манифестом (п. 1) выбор всё равно из двух
слов. Именно поэтому запрет на третье значение и сброс корня — одно
решение, а не два: пока манифест не мог сказать ничего, кроме `.` и
`src`, соглашение и манифест обязаны называть корень ОДНИМ словом.

**Диагностика.** Несовпадение декларации в сброшенном корне —
по-прежнему `E_D78_MODULE_PATH_MISMATCH`; перечень ожидаемых форм теперь
включает root-peer-форму сброшенного корня (`module <owner-dir>`).
Неверное значение `[lib] src` — `E_MANIFEST_SRC_VALUE` с перечислением
двух допустимых.

**Приёмка (план 267).** Позитивная фикстура: многофайловый сброшенный
корень + вложенная папка, типы видны без импортов, `nova build` и
`nova check <каталог>` дают ОДИН вердикт. Негативная: `[lib] src =
"source"` → `E_MANIFEST_SRC_VALUE`. И шаг, сравнивающий диагностику
языкового сервера с компилятором на МНОГОФАЙЛОВОМ модуле с внешней
зависимостью — на одиночном файле без импортов оба зелены, и такой шаг
не доказал бы ничего (см. №531).

Язык-меняющее (резолюция модулей путём file path ↔ module name).

#### Структура nova-lang репозитория

Сам репозиторий языка (этот) использует **specific layout**, который
служит **эталоном** для других пакетов и закреплён в spec'е чтобы
будущие libs/тулинг знали где что искать:

```
nova-lang/
├── compiler-codegen/        Rust компилятор: парсер, type-checker, treewalk-interp + C-codegen
├── std/                     стандартная библиотека Nova — package root (nova.toml: [lib] src = "src")
│   ├── nova.toml
│   └── src/                 весь `.nv` (Plan 195 — std на src/; module-path НЕ включает "src")
│       ├── collections/     hashmap, set, deque, vec, queue, ...
│       ├── crypto/          md5, sha1, sha256, hmac, jwt
│       ├── encoding/        base64, hex, json, csv, ini, toml, url
│       ├── identifiers/     uuid, ulid, snowflake
│       ├── checksums/       crc32, fnv
│       ├── time/            duration, cron
│       ├── path/            path, glob
│       ├── math/            complex, statistics
│       ├── text/            regex, markdown_minimal, diff
│       ├── data/            semver, semver_range, sql
│       ├── concurrency/     rate_limiter, retry
│       └── (новые домены — net/, io/, testing/, и т.д.)
├── examples/                демо-программы и tutorial snippets
│   └── *.nv                 (НЕ stdlib — это именно examples)
├── nova_tests/              .nv-тесты bootstrap'а (package `nova_tests`)
├── spec/                    spec-документация (этот файл здесь)
└── docs/                    plans, articles, research
```

**Принципы layout'а:**

1. **`std/` ≠ `examples/`.** `std/` — production-код стандартной
   библиотеки. `examples/` — туториальные snippets и демо-программы,
   которые **используют** stdlib.

2. **Имя папки `std/` = префикс модуля `std.`.** Module path 1:1
   соответствует file path от source root (`std/src/`, см. амендмент
   Plan 195 выше) **без специальных маппингов** (см. правило
   `Path / module enforcement` выше). Файл `std/src/encoding/base64.nv`
   объявляет `module std.encoding.base64`; ничего не разворачивается
   в имени, ничего не подразумевается (слово `src` в module-path не
   участвует).

3. **Группировка по домену, не по типу артефакта.** Каждая папка в
   `std/` — semantic domain (`crypto`, `encoding`, `time`),
   а не «source-files vs tests vs docs». Тесты живут рядом с
   модулем (внутри `.nv`-файла через `test "..." { }` блоки) —
   см. [03-syntax.md → D29](03-syntax.md#d29).

4. **Плоская иерархия внутри домена.** Без подпапок второго уровня
   (`std/src/crypto/md5.nv`, не `std/src/crypto/hash/md5.nv`). Если
   домен растёт до 15+ файлов — рассматривать подкатегорию.

5. **Прецеденты.** Go (`net/http/`, `encoding/json/`), Python
   (`Lib/http/`, `Lib/json/`), Rust (`library/std/src/collections/`).
   Все три используют **доменную flat-иерархию**, не type-based
   (как Maven/Gradle src/main/java). Имя `std/` повторяет Rust'овский
   `library/std/`, но без обёртки `library/`.

Этот layout фиксируется как **convention**, не как обязательное
правило для пользовательских пакетов. `std/` — каноничный пример
доменной flat-иерархии.

Вопрос «почему `std/`, а не `stdlib/`?» — короткое имя сохраняет
краткость импортов (`import std.encoding.json` vs
`import stdlib.encoding.json`) и **избавляет от спецправила**
«папка `stdlib/` мапится в префикс `std.`» — path 1:1 = module без
исключений. `stdlib/` рассматривался; отвергнут в пользу `std/`
по этим двум причинам.

#### Именование внешних пакетов-репозиториев (амендмент, Plan 192, 2026-07-10)

Правило `Path / module enforcement` выше определяет именование **модулей**
(`module path = file path`, `package_name` в `nova.toml`), но не задаёт
конвенцию для **внешних пакетов-репозиториев** (в т.ч. native-backed —
несущих `.c`/`.lib`). Вводится по традиции Cargo/Go:

| Сущность | Конвенция | Пример |
|---|---|---|
| Репозиторий | `nova-<пакет>` (kebab, префикс `nova-`) | `nova-tls`, `nova-http` |
| Имя пакета (`nova.toml [package] name`) | `<пакет>` (snake, без префикса) | `tls`, `http` |
| Корень модуля | `<пакет>.*` (path 1:1 = module) | `import tls.{TlsStream}` |
| Native-артефакты | подкаталог `native/` пакета | `native/tls_shim/` |
| C-символы шима | публичные (extern для .nv) — `<пакет>_*`; static-хелперы — `_<пакет>_*` (или `_<аббр>_*`, как `_nn2_*` в net.c); **`nova_*` зарезервирован рантайму** | `tls_read_tls`, `_tls_buf_ensure` |

Префикс `nova-` на **репозитории** (не на имени пакета) отделяет
экосистемную принадлежность от короткого импорта: репозиторий
`github.com/…/nova-tls` содержит пакет `tls`, импортируемый как
`import tls.{…}` — префикс не протекает в код (ср. Go `google.golang.org/grpc`
→ `import "…/grpc"`; Rust crate `serde` в репозитории `serde`).

Native-backed пакет декларирует свои C-артефакты через `[ffi]`
(`c_shims` → компилируются clang'ом из тулчейна, `include_dirs`, `libs` →
линкуются; см. [ffi-cookbook](../../docs/guide/ffi-cookbook.md) и
[authoring-a-module](../../docs/guide/authoring-a-module.md)); при импорте
модуля билд-система компилирует/линкует их автоматически — без правок
компилятора под каждый пакет. Подключение внешней репы — существующим
механизмом `[dependencies] { git = "https://…/nova-tls", tag = "…" }` (Plan
03.1/03.2). Эталонный STANDALONE-образец паттерна — репозиторий `nova-tls`.

> **RETRACTED — `[ffi.staticlib]` (Plan 195, 2026-07-11).** Прежний
> `[ffi.staticlib] build="cargo"` (Rust-крейт-staticlib как пользовательский
> паттерн) снят: тулчейн Nova = компилятор + clang, native-модуль обязан
> собираться БЕЗ Rust/cargo. Единственный native-канон — `[ffi]` (.c+.lib).
> Механизм удалён из `manifest.rs`/`test_runner.rs` (волна `tls-mbedtls-195`);
> TLS-бэкенд переведён rustls→mbedTLS (C). Амендирует Plan 192-абзац выше.

> **Амендмент (Plan 193 Ф.2 / 195 vendored, 2026-07-13) — расширение `[ffi]`:**
> - **`lib_dirs = ["..."]`** — каталоги поиска `libs` (`-L`-propagation во все три
>   тулчейна); пути относительно каталога `nova.toml` пакета. При объявленном
>   `lib_dirs` включается **detect-and-degrade**: отсутствующая либа даёт тестам
>   честный `SKIP «[ffi] lib <name> not found in lib_dirs»` вместо link-FAIL.
> - **`vendor_src_dirs = ["..."]`** — каталоги vendored C-исходников; если либа из
>   `libs` не найдена в `lib_dirs`, тулчейн ОДИН раз компилирует все `.c` из этих
>   каталогов (clang/cl, калька libuv build-and-cache) и архивирует в
>   `lib_dirs[0]` под ожидаемым именем — далее кэш по наличию файла. Generic:
>   тулчейн не знает имён библиотек (эталон — mbedTLS в `nova-tls`).
> - Каждой найденной/собранной либе шим-код получает define
>   **`NOVA_FFI_HAVE_<LIB>`** (uppercase имя) — для условной компиляции реального
>   пути против stub'а.
> **Границы `src/`-канона (владелец 2026-07-13):** `src/` обязателен для БИБЛИОТЕЧНЫХ пакетов
> (отделяет отгружаемый API-код: `std/src/`, `nova-tls/src/`). ТЕСТОВЫЕ/витринные корпуса живут БЕЗ
> `src/`-обёртки — `spec_tests/`, `examples/` (аналогия Rust: `tests/`/`examples/` рядом с `src`,
> не внутри): у них нет экспортируемого API, содержимое и есть контент.
> - `[ffi]`-конфиг **зависимости** резолвится от каталога ЕЁ `nova.toml`
>   (manifest_dir), не от source_root — dep-пакеты с `[lib] src = "src"`
>   линкуются корректно.

#### Lockfile — `nova.lock`

TOML-формат, имя lowercase, единообразно с `nova.toml`. Auto-generated,
commit в VCS обязателен:

```toml
# nova.lock — auto-generated, не редактировать вручную
version = 1                                 # формат lockfile

[[package]]
name = "serde"
version = "1.2.5"
source = "registry+https://nova-registry.org"
hash = "sha256:abc123..."
dependencies = ["std-utils 0.3.1"]

[[package]]
name = "internal-utils"
version = "0.1.0"
source = "git+https://github.com/...#commitsha"
hash = "sha256:def456..."

[[package]]
name = "local-lib"
version = "0.1.0"
source = "path+../local-lib"                # для local — без hash
```

Префикс в `source` показывает тип источника:

| Префикс | Значение |
|---|---|
| `registry+<url>` | взято из реестра, скачан tarball |
| `git+<url>#<commit>` | git clone + checkout commit |
| `path+<path>` | local path (нестабильно между машинами, без hash) |

Без префикса формат был бы неоднозначным. С префиксом — однозначно
для tooling'а и для человека.

> **Реализация (Plan 03.1).** Пример выше — целевой формат registry-
> эпохи. Реализованное подмножество (`path`/`git`-deps) использует
> раздельные поля вместо комбинированного `source`-префикса — точный
> формат см. в разделе «Реализация: Plan 03.1» ниже.

#### Resolution — SAT с lockfile

Используется **SAT-алгоритм** (стандарт индустрии 2020+: Cargo, npm,
Poetry, Maven). Конкретная реализация — **pubgrub** (open-source,
доказательно корректный, используется Cargo и Dart). Это implementation
detail, не часть language spec.

**Свойства:**
- Решает «найди такой набор версий чтобы все ограничения выполнились»
- Может выбрать **более новую** версию транзитивной dep если безопасно
- При обновлении одной dep лочит остальные через lockfile
- Воспроизводимость через lockfile

`Go-style MVS` отвергнут: проще, но «застывает» зависимости — security
updates требуют ручного bump'а каждой dep отдельно.

#### Registry chain — цепочка реестров

Глобальная конфигурация в `~/.nova/config.toml`:

```toml
[registry]
default = [
    "https://nova.bank.local/proxy",        # 1. Внутренний прокси банка
    "https://nova-registry.org",             # 2. Публичный реестр
    "direct"                                  # 3. git URLs из deps clone'аются напрямую
]
```

**Алгоритм для `serde = "1.2"`:**
1. GET `https://nova.bank.local/proxy/serde/...` — найдено? Берём.
2. Не найдено / network error → следующий source.
3. GET `https://nova-registry.org/serde/...` — найдено? Берём.
4. Не найдено → fail (для name+version из реестра; `direct` имеет
   смысл только для `git`-зависимостей).

**Per-project override** в `nova.toml` — то же поле локально:

```toml
# nova.toml
[registry]
default = ["https://my-team.local/registry"]    # override global
```

**Auth/credentials** — отдельный файл, **вне VCS**:

```toml
# ~/.nova/credentials.toml
[registry."nova.bank.local"]
token = "..."
```

**Offline mode** через CLI flag — для closed networks:

```sh
nova build --offline                            # только локальный кэш, без сети
```

**Назначение цепочки:**

| Среда | Конфигурация |
|---|---|
| Корпоративная (банк, санкции) | внутренний прокси первым; кэширует public, audit'ит |
| Closed network | только internal, public недоступен |
| Open-source разработка | public registry + direct |
| Mix (private + public deps) | internal-then-public chain |

Прецедент — Go `GOPROXY` с chain'ом + Maven/Cargo per-project override.

#### Workspace — monorepo

`[workspace]` секция в root `nova.toml` объявляет multi-package
проект:

```
my-project/
├── nova.toml                # [workspace] members = ["server", "client", "common"]
├── nova.lock                # ОДИН lockfile на всё workspace
├── server/
│   └── nova.toml            # [package] name = "server"
├── client/
│   └── nova.toml            # [package] name = "client"
└── common/
    └── nova.toml            # [package] name = "common"
```

```toml
# Корневой nova.toml
[workspace]
members = ["server", "client", "common"]
```

**Свойства:**
- Один lockfile на всё workspace — гарантирует одинаковые версии
  транзитивных deps между пакетами
- Один build cache (быстрее перекомпиляция)
- Внутренние deps по path: `server/nova.toml` пишет
  `common = { path = "../common" }`

Стандартная практика для backend monorepo (microservices в одном репо).

#### Prelude control attributes (D174, Plan 107, 2026-05-27)

Управление auto-import prelude через **pre-module атрибуты** — консистентно с
`#cfg`/`#doc`/`#forbid` (D99 §«Позиция»):

```nova
// Полный opt-out — никаких авто-импортов
#no_prelude
module my.realtime

// Selective opt-in — только core + runtime
#prelude(core, runtime)
module my.dsl

// Комбинирование: prelude + shadow suppressor
#prelude(core, runtime, errors)
#allow(shadow)
module collections.range
```

**`#no_prelude`** — полный opt-out. Применение: real-time/embedded (prelude
содержит GC-код), bootstrap уровни, обучающие примеры с explicit visibility.

**`#prelude(names…)`** — selective opt-in. Валидные имена:
- `core` — `Option`/`Result`/`Some`/`None`/`Ok`/`Err`/`Error`/`Ordering`.
- `runtime` — `panic`/`exit`/`assert`/`debug_assert`/`print`/`println`.
- `errors` — `RuntimeError` (6 variants) + `ReadBufferError`.
- `collections` — `Iter[T]` protocol.
- `protocols` — `From`/`Into`/`Hash`/`Equal`/`Compare`/`Display`.
- `effects` — `Fail[E]` + `Time` + `Mem`.

Имена валидируются resolver'ом — `#prelude(badname)` → compile error.
Пустой `#prelude()` → **compile error**: `"use #no_prelude for empty prelude"`.

**`#allow(shadow)`** — suppress `W_PRELUDE_SHADOW` lint (D125) на уровне
модуля. Применение: DSL с переопределением prelude имён, test fixtures.

**`_module.nv` inheritance:** `#no_prelude` / `#prelude(...)` в `_module.nv`
наследуются всеми peers folder-module (D174 + D100). Per-file override
folder-level: если peer сам объявляет `#prelude(core)`, а `_module.nv` — `#no_prelude`,
peer wins. Полная спецификация — [D371](#d371-prelude-control-attributes).

Без атрибутов — full prelude facade (default, D26).

> **История:** Plan 62.F (2026-05-15) ввёл inline-клаузы `no_prelude` /
> `partial_prelude(...)` на module-line; Plan 62.F.bis (2026-05-18) добавил
> `allow_prelude_shadow`. Plan 107 (2026-05-27) перенёс их в pre-module
> атрибуты (`#no_prelude` / `#prelude(...)` / `#allow(shadow)`) согласно
> D174 — inline-формы удалены с hard error + migration hint.

#### Конвенции имён

- **Пакет** — `name` в `nova.toml`, snake_case (`my_project`).
- **Модуль** — иерархическое имя через точки (`admin.audit`).
- **Файлы** — snake_case (`audit.nv`, не `Audit.nv`).
- **Workspace member** — имя папки = имя пакета (по convention).

### Почему

1. **TOML формат.** Cargo/npm поверх JSON/TOML; TOML читаемее для
   человека и LLM, поддерживает комментарии.
2. **Минимум обязательных полей.** `name` + `version` достаточно для
   простого проекта. Всё остальное — постепенный opt-in.
3. **Registry chain — Go GOPROXY style.** Один из лучших дизайнов
   индустрии: простая ENV-переменная или TOML-список, понятная
   семантика «попробуй по очереди». Покрывает корпоративные и
   open-source сценарии без отдельных модов.
4. **Lockfile обязателен в VCS.** Воспроизводимые сборки — стандарт
   2020+. Отдельный файл (vs встроенный в manifest) — manifest
   стабильнее.
5. **SAT resolution** — стандарт индустрии, лучший trade-off между
   гибкостью и автоматическими updates. MVS (Go) проще, но «застывает»
   зависимости.
6. **`source = "registry+<url>"` префикс.** Cargo прецедент,
   однозначное различение типов источников без множества полей.
7. **Workspace** — критично для backend monorepo. Cargo доказал
   эффективность.
8. **Path/module enforcement** — AI-friendly. LLM получает
   compile error с suggestion, а не undefined behavior.
9. **Prelude opt-out per-file** — гранулярнее чем per-project, согласовано
   с D64 `realtime { ... }` блоками per-function. Pre-module атрибуты
   `#no_prelude` / `#prelude(...)` / `#allow(shadow)` (D174, Plan 107)
   дают спектр от полного opt-out до tone-down диагностики при shadowing.
   Наследуемы через `_module.nv` (D100).
### Что отвергнуто

- **JSON manifest** (npm-стиль `package.json`). JSON не поддерживает
  комментарии, плохо читается LLM/человеком в больших файлах.
- **YAML manifest**. Whitespace-sensitive, известный источник ошибок,
  обширное spec'ирование (3 редакции).
- **`Cargo.toml` имя**. PascalCase нарушает D30 (snake_case для модулей
  и файлов). `nova.toml` единообразно.
- **Lockfile в JSON** (`package-lock.json`). TOML единообразен с
  manifest.
- **MVS (Go-style)** алгоритм резолюции. Простое, но «застывает» deps.
  Современный consensus за SAT.
- **Decentralized registry** (Go style — каждый dep это URL). Сложнее
  для security audit, нет центрального discovery. Chain покрывает
  корпоративные сценарии без decentralization.
- **Wildcard в version requirements** (`serde = "*"`). Запрещён
  resolver'ом — порождает невоспроизводимые сборки.
- **`[bin]` (single section)** для бинарей. `[[bin]]` (array of tables)
  единообразен для 1+ бинарей, не требует переключения форматов.
- **Несколько lockfile в workspace**. Один lockfile гарантирует единые
  версии транзитивных deps — иначе server и client получают разные
  serde, что ломает type-compat.
- **Auto-detect manifest fields** (через scan кода). Явное лучше
  неявного, AI-friendly.

### Цена

1. **Tooling сложность.** SAT resolver — нетривиальная реализация
   (pubgrub можно использовать готовый). Registry protocol, lockfile
   format, workspace coordination — это всё нужно реализовать.
2. **Bootstrap problem.** Сама Nova-stdlib должна жить **до** появления
   tooling'а. Решение: stdlib монолитна на ранних этапах (всё в
   `std/<домен>/*.nv`), package tooling появляется параллельно
   с self-hosted compiler.
3. **Central registry — открытый вопрос.** Когда появится,
   нужна команда поддержки (хостинг, security policy, DMCA, etc.).
   До появления — только local + git URLs.
4. **Backward-compat lockfile format.** Поле `version = 1` — для
   будущих миграций. v2 lockfile должен парситься старым tooling'ом
   с понятным error'ом.

### Реализация: Plan 03.1 / 03.2 (`path`/`git`-зависимости, version-резолюция)

D78 выше описывает **полный** целевой tooling-стек. Реализованы первые
срезы — [Plan 03.1](../../docs/plans/03.1-path-git-dependencies.md)
(`path`/`git`-зависимости) и
[Plan 03.2](../../docs/plans/03.2-version-resolution.md) (semver-диапазоны
+ резолвер). Без central registry.

**Что работает:**

- Парсинг `[dependencies]`: `{ path = "..." }`, `{ git = "...",
  rev|tag|branch = "..." }`, и `"<version>"` (registry-форма — парсится,
  но **не резолвится** до Plan 03.3).
- Межпакетный резолв: первый сегмент import-пути — имя объявленной
  зависимости; модуль резолвится в её дереве правилами D29. Импорт чужого
  пакета **обязан** идти через `[dependencies]` — workspace-членство само
  по себе пакет импортируемым не делает (explicit dependency-граф).
  `std` — неявное исключение. `internal/` (rule H) зависимости снаружи
  недоступен. Правило видимости формализовано отдельным решением —
  [D369](#d369-межпакетный-импорт--только-через-объявленную-зависимость).
- `git`-зависимости: bare-клон + worktree-checkout по commit'у в кэше
  (`$NOVA_HOME/git` либо `~/.nova/git`); offline-режим `NOVA_OFFLINE=1`.
- `nova add` / `nova update` — правка `[dependencies]` + `nova.lock`.

**Фактический формат `nova.lock.toml`** (v1, реализованное подмножество;
имя файла — `nova.lock.toml`, см. амендмент Plan 233 ниже) — раздельные
поля вместо комбинированного `source`-префикса; registry-записи (с
`hash`) добавит Plan 03.3:

```toml
version = 1

[[package]]
name = "mathlib"
source = "path"
path = "../mathlib"

[[package]]
name = "gitlib"
source = "git"
git = "https://example.org/gitlib.nv"
pin = "version:^1.0"                 # исходный пин из nova.toml
version = "1.4.2"                    # выбранная резолвером semver (Plan 03.2)
commit = "a1b2c3d4e5f6..."          # точный commit — integrity-пин
```

`git`-commit криптографически адресует дерево исходников — это и есть
tamper-evidence 03.1 (паритет с `Cargo.lock`). Отдельный `sha256` дерева,
подписи и SBOM — supply-chain hardening Plan 03.4. `path`-deps без
hash-пина (локальны, мутабельны). Неизвестные ключи парсер игнорирует —
формат расширяется без breaking change.

**Plan 03.2 ✅ — version-резолюция.** Добавлена пин-форма
`{ git = "URL", version = "^1.2" }`: версия выбирается среди semver-тегов
репозитория backtracking-резолвером (транзитивно согласованно для всего
дерева), `nova.lock` фиксирует поле `version` → воспроизводимость
(`pin`-поле хранит исходный диапазон, `version` — выбранную версию).
`nova update [--precise NAME@VERSION]` пере-резолвит. Нормативно — D139.

**Отложено:** central registry (Plan 03.3), `nova audit` /
effect-surface / capability-confined deps (Plan 03.4),
`[dev-dependencies]`, `[features]`-резолюция; PubGrub-CDCL — followup
registry-масштаба (D139).

> **Амендмент (Plan 233, владелец 2026-07-26) — прокси для скачивания
> пакетов + переименование lock/override-файлов.**
>
> **§1. Прокси.** Прокси — свойство СРЕДЫ разработчика/CI, не пакета
> (прецедент: cargo `~/.cargo/config.toml` `[http].proxy`, НЕ
> `Cargo.toml`; go `GOPROXY` env) — коммитимый `nova.toml` создал бы
> переносимость-ловушку (у каждого своя сеть). В коммитимом `nova.toml`
> `[net] proxy` **НЕ поддерживается** (осознанно). Резолв — слоями,
> ПЕРВЫЙ существующий выигрывает:
> 1. env `NOVA_PKG_PROXY`, либо стандартные `HTTPS_PROXY`/`HTTP_PROXY`
>    (git уважает их сам — наш git-вызов не стерилизует env,
>    `git_cache::run_git` не вызывает `env_clear()`).
> 2. `[net] proxy = "..."` в НЕкоммитимом `nova.override.toml` рядом с
>    `nova.toml` (ближайший вверх по дереву — тот же поиск, что
>    `[replace]`).
> 3. `[net] proxy = "..."` в глобальном пользовательском
>    `~/.nova/config.toml` (либо `<NOVA_HOME>/config.toml`) — новый
>    файл-слой, минимальная реализация (только `[net] proxy`, forward-
>    compat парсер).
>
> Резолвнутое значение передаётся git-вызову явным `-c http.proxy=<url>`
> (единый git config key для http:// и https://) — покрывает и
> `NOVA_PKG_PROXY` (не git-нативная переменная), и файловые слои 2/3, о
> которых git ничего не знает. Реализация — `compiler-codegen/src/
> pkg_proxy.rs` (слои резолва) + `git_cache.rs::run_git` (инъекция).
>
> **§2/§2а. Переименование.** Итоговая схема имён (согласована с
> владельцем, три итерации): `nova.toml` (без изменений) / **`nova.lock`
> → `nova.lock.toml`** / **`nova.local.toml` → `nova.override.toml`**.
> Мотивация lock: расширение `.lock` абстрактно — редакторы не включают
> TOML-подсветку без плагина; `.lock.toml` (двойное расширение,
> прецедент `*.d.ts`/`*.tar.gz`) даёт универсальную подсветку везде.
> Мотивация override: `nova.local.toml`/`nova.override.toml` — визуальная
> коллизия «local»/«lock» снята, «override» точнее описывает содержимое
> (replace-пути И `[net] proxy` — оба оверрайды резолва, не просто
> «локальные» настройки); прецедент механики — `docker-compose.override.yml`.
> Оба файла **не коммитятся** (`.gitignore`).
>
> **Миграция (реализовано тем же слиянием).** Резолвер/писатель читает
> ОБА имени (старое и новое); старое имя при чтении даёт deprecation
> warning (`W_LOCK_LEGACY_NAME` для lock, `W_OVERRIDE_TOML_DEPRECATED`
> для override); ПИШЕТ всегда новое имя. `nova_codegen::lockfile::load`
> проверяет `nova.lock.toml`, при отсутствии — fallback на legacy
> `nova.lock`; `sync`/`nova add`/`nova update` пишут только
> `nova.lock.toml` (legacy-файл, если был, не удаляется автоматически —
> least-surprise, следующее чтение уже берёт новое имя без warning).
> `nova_codegen::manifest::parse_manifest` аналогично для
> `nova.override.toml`/`nova.local.toml` (секция `[replace]`). Если
> присутствуют ОБА имени в одной директории — новое побеждает без
> warning.

### Связь

- [D29](#d29-модули-и-импорты) — модули, иерархия, импорты. D78
  расширяет: где лежат модули относительно корня, как резолвятся
  внешние пакеты.
- [D26](08-runtime.md#d26) — prelude. D78 описывает opt-out.
- [D30](03-syntax.md#d30) — конвенции имён модулей и файлов.
- [D369](#d369-межпакетный-импорт--только-через-объявленную-зависимость)
  — расширяет D78: правило видимости межпакетного импорта (только через
  объявленную `[dependencies]`-зависимость).
- [D64](04-effects.md#d64) — `realtime { }` блок; prelude opt-out
  полезен для real-time uses.
- [std/data/semver.nv](../../std/data/semver.nv) —
  semver используется для `version` поля и для resolver-сравнений.

### Открытые вопросы

- **Central registry hosting.** Когда появится `https://nova-registry.org`?
  До появления — только git URLs и local paths. Q-central-registry.
- **Registry API spec.** Точный HTTP API реестра (как
  `https://crates.io/api/v1/crates`). Q-registry-api.
- **Security model.** SBOM (software bill of materials), supply-chain
  attacks, signed packages? Q-package-security.
- **Build script / hooks.** `cargo build.rs` — нужны ли native build
  steps в Nova? Q-build-scripts.
- **Feature combinations validation.** SAT над features (как Cargo)
  vs simple bool flags. Q-features-resolution.
- **Cross-compilation.** Target-specific deps (`[target.x86_64-linux]`).
  Q-cross-compile.

### Эволюция

До D78 в [D29](#d29-модули-и-импорты) `nova.toml` был упомянут как
«манифест проекта», но **без** описания формата. Резолвинг сторонних
пакетов и lockfile вообще не были зафиксированы. На практическом
backend-проекте это блокирующий пробел.

D78 фиксирует **полный tooling-стек**: формат manifest'а, lockfile,
registry chain (с поддержкой closed networks / proxy), SAT-resolution,
workspace, prelude opt-out, path/module enforcement.

Прецеденты:
- **Cargo.toml + Cargo.lock** — основной образец (TOML, sections, SAT).
- **Go GOPROXY chain** — для registry mirror.
- **npm workspaces / Cargo workspaces** — multi-package monorepo.
- **Maven settings.xml mirrors** — corporate proxy stories.

---

## Пример: иерархическая структура test-suite (D29 в действии)

Реальный пример организации test-suite показывает применение D29
(strict file ↔ module correspondence) + D30 (snake_case naming) +
D78 (nova.toml package).

### `nova_tests/` layout

> **Note (2026-05-07):** Папка переименована из `tests-nova/` в
> `nova_tests/`. Имя директории должно совпадать с `package.name`
> внутри `nova.toml` (D78 path/module enforcement: иначе declared
> `module nova_tests.basics.literals` не сматчится с file path
> `tests-nova/basics/literals.nv`).

```
nova_tests/
├── nova.toml                # workspace member, name = "nova_tests"
├── basics/                  # = D-области 01-philosophy + базовый syntax
│   ├── literals.nv          # module nova_tests.basics.literals
│   ├── operators.nv         # module nova_tests.basics.operators
│   └── ...
├── types/                   # = 02-types
├── syntax/                  # = 03-syntax
├── effects/                 # = 04-effects
├── concurrency/             # = 06-concurrency
├── runtime/                 # = 08-runtime
└── modules/                 # = 07-modules
```

### Соглашения

1. **Группа = тематическая область** spec/decisions/. Тест на feature
   D71 (parallel for → []T) лежит в `concurrency/`, тест на D76 (Mem
   effect) — в `runtime/`.
2. **Имена файлов** — snake_case без нумерации (D30). Файл
   `concurrency/parallel_for.nv` — это `module nova_tests.concurrency.parallel_for`.
3. **Module path = filesystem path.** Первая компонента — package name
   (`nova_tests` из `nova.toml`), затем подкаталоги, затем файл.
4. **Keyword collisions избегаются.** Если файл/группа конфликтует с
   keyword'ом (`select` — keyword), используется `_test` суффикс:
   `concurrency/select_test.nv` → `module nova_tests.concurrency.select_test`.

### Преимущества (vs плоский нумерованный layout)

- **Findability.** Concurrency-тесты лежат рядом, не размазаны через
  весь корень по нумерации `38, 40, 41, 42, ..., 52`.
- **By-topic, не by-creation-order.** При добавлении нового D-фичо тест
  ложится в соответствующую группу — нет поиска свободного numeric slot.
- **AI-friendly.** AI генерирует test imports / module-paths по
  filesystem-path — нет magic-mapping `01_literals → spec.literals`.
- **D29-compliance** автоматически.

### Anti-pattern: плоская нумерация

`01_literals.nv`, `02_operators.nv`, ..., `57_unwrap_or.nv` — был
ранний bootstrap-стиль. Проблемы:
- D30 запрещает не-snake_case символы (нумерные префиксы — это шум).
- Order-by-creation, не by-topic — рядом неродственные feature.
- Хрупкость: insert требует shift всех соседей или поиск slot'а.

После миграции (commit `a33b245`) этот anti-pattern удалён.


---

## D99. Conditional compilation: filename suffix + `#cfg`
<a name="current-d99"></a>
<!-- feature: modules; revised-by: -; revises: - -->

> **Function item applicability:** specified in [D495](#d495); D99's other
> conditional-compilation rules remain unchanged.

> **Function item applicability:** см. [D495](#d495); прочие формы и scope D99 остаются без изменений.

### Что

Два механизма platform/feature-conditional кода:

1. **Filename suffix convention** (Go-style) — для **OS routing**:
   ```
   std/net/
   ├── tls.nv               // shared signatures, always active
   ├── tls_windows.nv       // Windows-only peer
   ├── tls_linux.nv         // Linux-only peer
   └── tls_macos.nv         // macOS-only peer
   ```
   Recognized suffixes: `_windows`, `_linux`, `_macos`, `_unix`,
   `_posix`. Применяется к **peer-files** в folder-modules и к
   standalone tests. Без suffix → active всегда.

2. **`#cfg` attribute** — для **feature flags** и item-level OS routing.

   **Позиция (Plan 42.16):** module-level атрибуты идут **ПЕРЕД**
   `module` declaration (консистентно с item-level — `#cfg`/`#realtime`/
   `#pure` перед `fn`):
   ```nova
   #cfg(feature.experimental_io_uring)
   module net.tls

   export fn connect(host str) -> Connection { ... }
   ```

   **Синтаксис predicate (амендмент 2026-12-15 — `категория.имя` и операторы
   `|| && !`):**
   ```text
   cfg      := cfg_or
   cfg_or   := cfg_and ('||' cfg_and)*
   cfg_and  := cfg_not ('&&' cfg_not)*
   cfg_not  := '!' cfg_not | cfg_atom
   cfg_atom := '(' cfg_or ')' | 'os' '.' identifier | 'feature' '.' feature_name
   feature_name := identifier | string
   ```
   - `#cfg(os.linux)` — проверка ОС цели; `#cfg(feature.tls)` — проверка
     возможности из включённого набора.
   - `#cfg(A || B)` — OR. `#cfg(A && B)` — AND. `#cfg(!A)` — negation.
   - Precedence: `!` > `&&` > `||` (как C/Rust/Go). Скобки override.
   - Пример: `#cfg((os.linux || os.macos) && !feature.legacy)`
   - **Эволюция:** Plan 42.14 Ф.1 ввёл функц-форму `any/all/not`;
     Plan 42.16 заменил на операторы `|| && !`; Plan 42.18 заменил атом
     `key = "value"` на `категория.имя`. AST internal (`Any/All/Not`) не
     менялся — менялся только синтаксис ввода.

   **Правила записи атома.**
   - Категория — только `os` или `feature`. Названия категорий регистрозависимы и пишутся
     в нижнем регистре: `OS.linux`, `Feature.tls`, `target_os.linux` — ошибки.
   - За `os.` допустимы только имена ОС и семейств из таблицы ниже; любое
     другое имя — ошибка (неизвестная ОС).
   - За `feature.` идёт имя возможности. Открытая запись `feature.имя`
     требует, чтобы `имя` было идентификатором Nova и не ключевым словом.
     Имя вне грамматики идентификатора, включая ключевые слова, дефис и
     любую иную пунктуацию, пишется строкой Nova с её экранированием:
     `feature."http-2"`. Обе записи именуют одну возможность по значению
     имени после раскрытия экранирования; дефис в подчёркивание не
     заменяется.
   - Пробелы, переносы строк и комментарии допустимы между любыми токенами
     условия, кроме внутренностей атома: между категорией, `.` и именем
     их быть не должно (`os .linux`, `feature. tls` — ошибки).
   - Условие читается целиком: после атома допустимы только `)`, `&&`,
     `||` или конец условия. Текст после атома — ошибка.
   - Пустые части — ошибки: `#cfg()`, `#cfg(())`, `#cfg(!)`, `#cfg(!())`,
     `#cfg(A &&)`, `#cfg(|| B)`, `#cfg(A B)`, `#cfg(os.)`, `#cfg(.linux)`,
     `#cfg(feature."")`, одиночные `&` и `|`, отсутствующая `(` или `)`,
     лишняя точка (`os.linux.x`).

### Семантика

**Значения атомов.** Каждый атом имеет логическое значение для выбранной
конфигурации сборки (ОС цели и включённый набор возможностей):

| Атом | Значение true, когда |
|---|---|
| `os.windows`, `os.linux`, `os.macos` | выбранная ОС цели — одноимённая |
| `os.unix`, `os.posix` | выбранная ОС цели — `linux` или `macos`; синонимы, множества совпадают |
| `feature.<имя>` | `<имя>` входит в включённый набор возможностей побайтно |

Набор возможностей открыт: у возможности нет обязанного списка объявлений
(резолюция `[features]` манифеста отложена — D78). Поэтому имя, отсутствующее
в включённом наборе, даёт `false`, а не ошибку. Опечатка в имени возможности
и выключенная возможность неразличимы. Имена ОС закрыты: опечатка в имени ОС
или категории — ошибка.

**Проверка предшествует вычислению.** Все атомы всех атрибутов `#cfg`
объявления проверяются на допустимость до вычисления любого из них. Ошибка
не зависит от значения условия: неизвестная ОС или категория, пустое или
искажённое условие сообщаются и под `!`, и в ложной правой части `&&`, и в
правой части истинного `||`, и в условии, которое для текущей конфигурации
ложно. Отрицание и короткое замыкание не отключают проверку.

**Несколько атрибутов.** Цепочка атрибутов `#cfg` перед module или item
образует И: объявление активно, когда истинно условие каждого атрибута.
Порядок записи атрибутов на результат не влияет. Цепочка эквивалентна одному
атрибуту с `&&` между условиями.

**Отключённый файл и неактивная функция — разные состояния.**
- Атрибуты до `module` читаются и проверяются у каждого файла. Если хотя бы
  одно из их условий ложно, файл отключён: его тело не разбирается, items
  не регистрируются, peer_file не регистрируется, импорты не обходятся.
  Атрибуты после `module` в отключённом файле не читаются и не проверяются.
- Функция под ложным item-level условием неактивна по [D495](#d495): её AST
  и identity сохраняются, синтаксис объявления и тела остаётся
  действительным, но тело не проходит semantic checking, а строка не
  участвует в duplicate/coherence judgments, shadowing, overload resolution
  и эмиссии. Синтаксическая ошибка в теле неактивной функции — ошибка;
  обращение к необъявленному имени в нём — нет.

**Источники конфигурации.**

*Амендмент 2026-10-16 — выбор target OS для Carina emit (решение владельца).*
Для `novac emit` target OS выбирается в следующем порядке:

1. `novac emit --target-os <windows|linux|macos>` — явный выбор эмиссии;
2. `NOVA_TARGET_OS=<windows|linux|macos>`;
3. ОС host-компилятора.

Явный флаг имеет приоритет над переменной окружения. Неподдерживаемое,
пустое или повторно заданное значение — ошибка с ненулевым выходом; компилятор
не откатывается к следующему источнику выбора. Допустимы только `windows`,
`linux` и `macos`; значения `unix` и `posix` не выбирают ОС цели и являются
неподдерживаемыми. Выбранная ОС управляет только условной компиляцией
(`#cfg(os.…)` и OS filename suffix): флаг не выбирает и не запускает C
toolchain. `--target` зарезервирован для отдельной будущей интеграции C
toolchain.

*Амендмент 2026-12-15 — включённый набор возможностей (решение владельца).*
Набор возможностей, который читает `feature.<имя>`, выбирается в следующем
порядке:

1. Явный `--features` — его список и только он составляет набор целиком;
2. `NOVA_FEATURES` — если флаг не задан;
3. Пустой набор — если не заданы ни флаг, ни переменная.

Явный флаг полностью заменяет переменную окружения, а не дополняет её:
`NOVA_FEATURES=a` при `--features b` даёт набор `{b}`, и `feature.a` ложен.
Оба источника содержат один и тот же список: имена через запятую, пробелы
по краям имени отбрасываются, пустые имена пропускаются, повторы сходятся в
одно имя. Пустой список задаёт пустой набор. Набор возможностей `#cfg` не
связан с `[features]` Cargo и с `[features]` манифеста `nova.toml`.

| Mechanism | Scope | Detection |
|---|---|---|
| Filename suffix | peer-file / standalone test | filename stem suffix |
| `#cfg(feature.…)` | **перед** module / **перед** item | `--features` CLI / `NOVA_FEATURES` env / пустой набор |
| `#cfg(os.…)` | **перед** module / **перед** item | `novac emit --target-os` / `NOVA_TARGET_OS` env / host OS default |
| `#cfg(... \|\| && !)` | то же — operator predicate | проверка всех атомов, затем рекурсивный eval |

**Item-level `#cfg`** (Plan 42.14 Ф.2): `#cfg(...)` перед top-level
item (`import`, `export`, функция, тип или константа). `module`-декларация — разделитель: атрибуты до неё =
file-level, после (перед item) = item-level.

> Function item applicability is specified in [D495](#d495).
> This function-only refinement does not change the existing Type/Const,
> module, or peer rules below.

Ложное условие перед `module` отключает весь файл. После `module` оно действует только на следующее объявление.

**Диагностика.** Сообщение об ошибке пишется на английском, указывает на
ошибочную часть условия и называет корректную запись, если замена
однозначна:

| Условие | Указание |
|---|---|
| Неизвестная категория (`arch.x86`) | допустимые категории `os` и `feature` |
| Неизвестное имя ОС (`os.linxu`) | допустимые имена ОС и семейств |
| Старая запись (`target_os = "linux"`, `feature = "tls"`) | замена `os.linux`, `feature.tls` или `feature."<имя>"` |
| Пустая часть, лишняя точка, одиночные `&` или `\|`, отсутствующая скобка, текст после атома | позиция ошибочной части |
| Смешение старой записи с новой (`os.linux \|\| target_os = "macos"`) | старый атом и его замена |

### Совместимость

Амендмент 2026-12-15 вступает в силу с поставкой 0.1.18 вместе с
компилятором, std и преобразователем исходников. Переход одновременный:
старая запись перестаёт быть допустимой в том же выпуске, в котором
появляется преобразователь. Промежуточного выпуска с двумя записями нет.

| Действовавшая до 0.1.18 запись | Запись с 0.1.18 |
|---|---|
| `#cfg(target_os = "linux")` | `#cfg(os.linux)` |
| `#cfg(!target_os = "linux")` | `#cfg(!os.linux)` |
| `#cfg(target_os = "linux" \|\| target_os = "macos")` | `#cfg(os.linux \|\| os.macos)` |
| `#cfg(!target_os = "windows" && feature = "tls")` | `#cfg(!os.windows && feature.tls)` |

Замена сохраняет группировку, приоритет, отрицание и результат выбора для
каждой конфигурации, в которой старая программа была допустима. Значения
`unix` и `posix` переносятся без изменения смысла: `os.unix` и `os.posix`
истинны на том же множестве, что и раньше.

### Что НЕ входит

- `#cfg` в expression position (`if #cfg(os.linux) { ... }`).
- `#cfg(arch.…)` и иные категории, кроме `os` и `feature` — на ARM/x86
  differences. Future, если понадобится. Перенос семейства в другую
  категорию требует отдельного решения.
- Произвольные выражения, доступ к полям и синтаксис внутри тела функции.
- Cross-compile toolchain integration — `--target-os` выбирает только
  OS-ветви Nova и не является настройкой C toolchain. `--target` зарезервирован
  для отдельного плана интеграции C toolchain.

### Почему

Конкретные numbers vs альтернатив:

- **Go-only filename suffix** — мощно для OS routing, слабо для
  feature flags. Plan 18 P0 (TLS) требует и того, и другого.
- **Rust full `#[cfg(...)]` system** — рабочее, но cfg-expr +
  cfg-attr — лишняя complexity. Nova взяла операторы `|| && !` над
  атомами `категория.имя` (Plan 42.14, 42.16, 42.18), но БЕЗ
  cfg-в-expression-position и cfg-attr.
- **Запись `key = "value"`** — не показывает границу отрицания
  (`!target_os = "linux"` читается как отрицание равенства) и не отличает
  опечатку от выключенного условия. Запись `категория.имя` делает атом
  неделимым, а проверку имён — явной.
- **Только runtime branching** — dead code в binary + security risk
  (включён код для другой OS).

Filename + `#cfg` (с операторами над атомами, но без cfg-expr) покрывает
production кейсы при меньшей complexity чем полный Rust.

### Связь

- [Plan 42](../../docs/plans/42-folder-modules.md) — folder-modules.
- [Plan 42.12](../../docs/plans/42.12-cfg-conditional-compilation.md) — реализация.
- [Plan 42.18](../../docs/plans/42.18-cfg-dotted-predicates.md) — амендмент
  2026-12-15, [решение владельца](../../docs/dev/research/2026-12-15-cfg-syntax.md).
- [Plan 18](../../docs/plans/18-stdlib-roadmap.md) P0 — unblock'aется D99.

## D495. Function item applicability for target OS (2026-10-22) {#d495}
<a name="current-d495"></a>
<!-- feature: modules; revised-by: -; revises: D29 -->

### Что

Уточнить function-only поведение item-level `#cfg` из D99: платформенная
применимость функции определяется predicates для выбранной compilation
target и предшествует регистрации кандидатов и разрешению вызовов. Это не
общее расширение `#cfg`, feature support или dead-code elimination.

### Правило

* Все function AST nodes и их identity сохраняются; неактивная функция не
  удаляется до collect/check. Её тело не проходит semantic checking, а её
  callable row не участвует в duplicate/coherence judgments, shadowing,
  overload resolution или emission для выбранной target.
* Applicability — фильтр кандидатов, не новая overload-specificity axis. Если
  одинаковые сигнатуры одновременно активны для выбранной target, действует
  существующая duplicate-definition ошибка D84.
* Единый порядок действует для free, instance и static functions, включая
  own и handed/imported rows. Неактивная own row не shadow'ит активную
  imported row.
* Синтаксис и валидность объявлений сохраняются. Правило не меняет семантику
  Type/Const, module или peer items D99 и не задаёт глобальную reachability/DCE.

### Почему

Функциональная применимость должна быть частью одного разрешения кандидатов:
удаление Fn до collect теряет AST identity и source attributes, а отдельный
выбор в emitter/mono способен разойтись с выбранной строкой вызова. Фильтр по
target до name shadowing и duplicate judgment сохраняет D84 для одновременно
активных определений и не вводит новую ось перегрузки.

### Что заменено

* Function-only уточнение D99 item-level applicability и D84 declaration /
  resolution order; при расхождении этих старых формулировок действует D495.
* Связанные D267/D29/D125/D371 носят указатели на этот function-only порядок;
  их обычные правила, включая full-shadow типа в D371, не меняются.

---

## D100. `_module.nv` peer — module-config convention

### Что

Опциональный special peer-файл с именем `_module.nv` в folder-module
с module-level attributes (`#forbid`, `#doc`, `#cfg`, `#no_prelude`, `#prelude(...)`).
Эти attributes **наследуются всеми peers** этого folder-module.

```
admin/
├── _module.nv      // #forbid Net  (module-level)
├── users.nv        // inherits #forbid Net
├── audit.nv        // inherits #forbid Net
└── helpers.nv      // inherits #forbid Net
```

### Правила

1. `_module.nv` обязан декларировать тот же `module parent.X` что и
   остальные peers (rev-3 manifest check).
2. Может содержать **ТОЛЬКО** module-level attributes — никаких
   `items` (Fn/Type/Const/Test/Let). Парсер не enforced'ит, но
   convention strict.
3. `#forbid X Y` — applied capability-check'ом ко всем functions
   compiled module (включая peer'ы и transitive imports).
4. `#doc "..."` — accumulated for [D101](#d101) → Plan 45 consumer.
5. `#cfg(...)` — определяет active state ВСЕГО folder-module (если
   `_module.nv` cfg-off, весь folder skip'ается).
6. `_module.nv` НЕ запускается как standalone test (test_runner walker
   exclude'ит).
7. `#no_prelude` и `#prelude(...)` (D174) — наследуются peers; resolver
   pre-scan'ит `_module.nv` до принятия решения об auto-import prelude.
   Per-file override folder-level: если peer сам декларирует prelude-атрибут,
   он имеет приоритет над `_module.nv` (Plan 107 Ф.3).

### Семантика propagation

Реализация: `resolve_imports_inline_ex` обнаруживает `_module.nv` peers
импортированных folder-modules, его attrs push'ятся в `inherited_attrs`,
которые merg'аются в **entry's** `module.attrs` в конце resolve loop.
CapabilityCtx видит merged attrs естественно.

Bootstrap limitation: attrs `_module.nv` **entry's own** folder-module
не пропагируются назад в entry (entry парсится first). Workaround:
объявить `#forbid` в самом entry-peer. Production-grade refactor —
parse entry's folder-module unified первым.

### Связь

- [Plan 42](../../docs/plans/42-folder-modules.md) правило I.
- [Plan 42.10](../../docs/plans/42.10-module-level-forbid.md) — реализация.
- [Plan 42.01](../../docs/plans/42-folder-modules.md#42-1) — file-level `#forbid`.

---

## D101. `#doc` attribute — module-level inline documentation

### Что

Module-level documentation через `#doc "..."` attribute. Multi-line
через несколько `#doc` строк.

```nova
#doc "Модуль admin — управление пользователями и аудит."
#doc ""
#doc "- Все операции требуют Auth capability."
#doc "- create_user логирует в audit."
module app.admin

export fn create_user(...) { ... }
```

### Правила

1. `#doc "..."` идёт **перед** `module` declaration (Plan 42.16 —
   консистентно с `#forbid`/`#cfg`).
2. Каждый `#doc` — одна строка text (regular `"..."` string literal,
   без интерполяции).
3. Multiple `#doc` накапливаются в порядке появления (вкладывается в
   `Module.attrs` как `ModuleAttrKind::Doc(String)`).
4. Codegen и type-checker **игнорируют** `#doc` — это инструмент для
   tooling (Plan 45 `nova doc`).
5. Multi-peer: каждый peer добавляет свои `#doc`. Plan 45 consumer
   определяет порядок merge (рекомендация: alphabetical filename).

### AI-first rationale

Rust `//!`-style inner doc-comments — IDE hover показывает purpose.
Nova `nova doc <module>` (Plan 45) — CLI. Inline `#doc` — **в коде**,
LLM получает context при чтении файла без CLI invoke.

Convention для multi-line: каждая строка отдельным `#doc`. Heredoc-
syntax не вводится (bootstrap simplicity).

### Связь

- [Plan 42.11](../../docs/plans/42.11-inline-module-doc.md) — реализация.
- [Plan 45](../../docs/plans/45-nova-doc.md) — `nova doc` consumer.
- [D100](#d100) — `_module.nv` может содержать `#doc` strings.

---

## D371. Prelude control attributes — `#no_prelude`, `#prelude(...)`, `#allow(shadow)`

> **Conditional functions:** D495 filters function candidates by target only;
> D371's type full-shadow and other prelude rules are unchanged.

> **AMEND (2026-07-11, [panic-assert-intrinsic]) — `panic`/`assert`/
> `debug_assert` opt out of this whole mechanism.** These three are
> **always-available compiler intrinsics** ([08-runtime.md → D13
> AMEND](08-runtime.md#d13-panic-vs-эффекты-что-не-является-эффектом)) —
> resolved in every module regardless of `#no_prelude`/`#prelude(...)`,
> exactly like `int`/`bool`/`never`/`Self`. They are listed under the
> `runtime` bucket below for historical/documentation reasons (that is
> where their canonical `extern "nova" fn` declarations still live, in
> `std/prelude/runtime.nv`), but opting out of `runtime` — or of prelude
> entirely via `#no_prelude` — does **not** hide them. The rest of the
> `runtime` bucket (`exit`/`print`/`println`) is unaffected and still
> requires `runtime` in scope.

### Что

Три **pre-module атрибута** для управления auto-import prelude (D26).
Консистентны с `#cfg`/`#doc`/`#forbid` — идут **ПЕРЕД** `module` declaration
(D99 §«Позиция», Plan 107, 2026-05-27). Заменяют inline-клаузы Plan 62.F /
Plan 62.F.bis.

### Правило

#### Грамматика (расширение `file-level-attrs`, D99)

```
file-level-attr  := prelude-attr | allow-attr | cfg-attr | doc-attr | …
prelude-attr     := "#no_prelude"
                  | "#prelude" "(" prelude-names ")"
prelude-names    := prelude-name ("," prelude-name)*    // ≥ 1; пустой запрещён
prelude-name     := "core" | "runtime" | "errors"
                  | "collections" | "protocols" | "effects"
allow-attr       := "#allow" "(" allow-target ")"
allow-target     := "shadow"                            // extensible
```

#### `#no_prelude` — полный opt-out

```nova
#no_prelude
module my.realtime

// Никаких авто-импортов; Option/Result нужно явно:
import std.prelude.core.{Option, Result}

// Исключение: panic/assert/debug_assert доступны без импорта — always-
// available compiler intrinsics (D13 AMEND, 2026-07-11), НЕ часть
// auto-import механизма, который этот атрибут выключает.
```

Применение: real-time/embedded (prelude содержит GC-код), bootstrap уровни,
обучающие примеры с explicit visibility.

#### `#prelude(names…)` — selective opt-in

```nova
#prelude(core, runtime)
module my.dsl

// Видимо: Option/Result/Some/None/Ok/Err/Error/Ordering (core)
// + exit/print/println (runtime); panic/assert/debug_assert видимы
// ВСЕГДА (always-available intrinsics, D13 AMEND 2026-07-11 — не
// зависят от этого списка вовсе).
// НЕ видимо: RuntimeError (errors), Iter (collections),
//            From/Hash/… (protocols), Fail[E]/Time/Mem (effects).
```

Валидные имена `prelude-name`:

| Имя | Содержимое |
|---|---|
| `core` | `Option`/`Result`/`Some`/`None`/`Ok`/`Err`/`Error`/`Ordering` |
| `runtime` | `exit`/`print`/`println` (+ `panic`/`assert`/`debug_assert`, always-available regardless of this list — D13 AMEND) |
| `errors` | `RuntimeError` (6 variants) + `ReadBufferError` |
| `collections` | `Iter[T]` protocol |
| `protocols` | `From`/`Into`/`Hash`/`Equal`/`Compare`/`Display` |
| `effects` | `Fail[E]` + `Time` + `Mem` |

Имена валидируются resolver'ом — `#prelude(badname)` → compile error со
списком валидных имён.

Пустой `#prelude()` → **compile error**:
```
error: `#prelude()` with empty list is not allowed
  use `#no_prelude` to disable all prelude auto-imports (D174)
```

#### `#allow(shadow)` — suppress W_PRELUDE_SHADOW

```nova
#allow(shadow)
module my.dsl

type Option { foo int }         // W_PRELUDE_SHADOW silenced
const PRELUDE_VERSION int = 99  // W_PRELUDE_SHADOW silenced
```

Подавляет structured `W_PRELUDE_SHADOW` lint (D125) на уровне модуля.
User-declaration по-прежнему wins; `#allow(shadow)` убирает только предупреждение.

Item-level suppress — DEFERRED (requires generic attribute parser).

#### Shadow распространяется на МЕТОДЫ (Plan 138.2 Ф.0c, 2026-06-11)

«User-declaration wins» — **full-shadow**: когда user re-declares имя
generic-типа из prelude / явного импорта с **другой арностью** (напр. user
`type Vec { x, y }` arity 0 поверх `Vec[T]` arity 1 из `import
std.collections.vec_owned.{Vec}`), user-тип выигрывает **целиком** — вместе
с его (отсутствующими) методами. Imported-generic'а методы (`Vec[T] @push`,
`@get`, …) **НЕ leak'ают** на user-redeclared receiver: их type-refs `Vec[T]`
не арити-чекаются против non-generic user-`Vec` (иначе E7310 `type Vec is not
generic, but 1 argument provided`), и record-литерал `Vec{x,y}` монорфизируется
в user-struct, а не через import-template. Вызов `v.push(1)` на user-`Vec` —
честная **no-method ошибка**, не silent-routing на prelude-`Vec`. Дискриминатор:
merged-метод несёт carrier-арность импорта (`Vec[T]` receiver → `generics.len()
≠ user-arity`); метод, написанный самим user'ом на его redeclared-типе, несёт
совпадающую арность и сохраняется. Mitigation против over-skip: правило fire'ит
ТОЛЬКО когда user объявил то же имя в entry-peer-files И merged-арность отличается
(легитимный `import …Vec` БЕЗ user-redeclare не затрагивается). Реализация —
type-checker `is_shadowed_import_method` (types/mod.rs) + codegen guards на
generic-registration / method-prepop / emit (emit_c.rs). Это уточняет
 implementation-уровень shadow с types-only на types+methods.

#### Конфликт `#no_prelude` + `#prelude(...)`

На одном файле нельзя комбинировать оба:

```
error: conflicting prelude attributes: `#no_prelude` and `#prelude(...)` cannot both be present
```

#### `_module.nv` inheritance

`#no_prelude` и `#prelude(...)` в `_module.nv` наследуются всеми peers
folder-module (D100 rule 7):

```
realtime/
├── _module.nv   // #no_prelude \n module realtime.lib
├── sched.nv     // module realtime.lib → inherits #no_prelude
└── timer.nv     // module realtime.lib → inherits #no_prelude
```

Per-file wins over folder: если peer сам декларирует `#prelude(core)` —
этот атрибут имеет приоритет над `#no_prelude` из `_module.nv`.

Resolver pre-scan'ит `_module.nv` до принятия решения об auto-import prelude
(Plan 107 Ф.3 — fix pre-existing bug где `_module.nv` attrs merge'ились
ПОСЛЕ prelude decision).

### Почему

1. **Консистентность с D99.** Все module-level attrs идут ПЕРЕД `module` —
   `#cfg`, `#doc`, `#forbid`. Inline-клаузы (Plan 62.F) были единственным
   исключением — нарушение, исправлено.
2. **`_module.nv` inheritance.** Pre-module attrs propagate через `_module.nv`
   естественно (D100 infrastructure). Inline-клаузы не могли.
3. **Короче.** `#prelude(core)` vs `partial_prelude(core)` — `partial_` лишнее.
   `#allow(shadow)` vs `allow_prelude_shadow` — с 19 до 13 символов.
4. **No footgun.** `partial_prelude()` молча трактовалось как `no_prelude`;
   теперь compile error с actionable hint.
5. **Расширяемость.** `#allow(X)` extensible до других suppressors.
   `#prelude(...)` extensible до аддитивного `+name`/`-name` если нужно.

### Что отвергнуто

- **Inline-клаузы (Plan 62.F / 62.F.bis).** Удалены (D174). Hard error с
  migration hint при встрече старого синтаксиса:
  ```
  error: inline `partial_prelude(...)` clause removed (D174, Plan 107)
    change:  module <path> partial_prelude(core, runtime)
    to:      #prelude(core, runtime)
             module <path>
  ```
- **`#prelude(*)` для explicit full prelude.** Не нужен — default уже full.
  Deferred Q-prelude-explicit-full.
- **`+name`/`-name` аддитивный синтаксис.** Deferred Q-prelude-additive-syntax.
  Нужен только если prelude вырастет настолько, что `#prelude(all-but-effects)`
  читается чище чем `#prelude(core, runtime, errors, collections, protocols)`.

### Сравнение с индустрией

| Язык | Механизм | Гранулярность | Позиция |
|---|---|---|---|
| **Rust** | `#![no_std]` | crate-level | inner attribute (crate root) |
| **Haskell** | `NoImplicitPrelude` + `import Prelude hiding (...)` | file-level | pragma + import |
| **Kotlin** | `@file:Suppress(...)` | file-level | before `package` |
| **Nova** | `#no_prelude` / `#prelude(...)` | file-level + folder-level | before `module` |

Nova лучше Rust (file vs crate granularity), лучше Haskell (не требует
отдельного `import Prelude hiding (...)` — группы достаточны), паритет с
Kotlin (`@file:` паттерн аналогичен `#attr` до декларации).

### Цена

1. **Breaking change.** 15 файлов на 2026-05-27 с inline-клаузами — compile
   error до миграции. Nova pre-production → grace period не нужен.
2. **Pre-scan `_module.nv`.** Один extra `fs::read_to_string` + partial parse
   в hot path. Mitigated: raw-text check перед full parse.
3. **Item-level `#[allow(shadow)]` не реализован.** Deferred. `#allow(shadow)`
   module-level достаточен для 99% use-cases.

### Связь

- [D26](08-runtime.md#d26) — prelude items (что находится в каждой группе).
- [D78](#d78-package-tooling-novatoml-novalock-registry-chain-workspace) — §«Prelude opt-out», amended.
- [D99](09-tooling.md#d99) — `#cfg` position rule. D174 следует тому же.
- [D100](#d100) — `_module.nv` inheritance (rule 7 добавлен).
- [D125](08-runtime.md#d125) — `W_PRELUDE_SHADOW` lint, подавляется `#allow(shadow)`.
- [Plan 107](../../docs/plans/107-prelude-attribute-syntax.md) — реализация.

### Открытые вопросы

- **Q-prelude-additive-syntax.** Нужна ли форма `#prelude(-effects)` для
  «full prelude минус один модуль»?
- **Q-item-level-allow-attr.** Item-level `#[allow(shadow)]` перед конкретным
  объявлением — когда добавить?

---

## D308. `prelude.core` развязан от `std.unicode` — char-методы через resolver-инъекцию, не через `core`-импорт

**Статус:** принято, реализовано ([Plan 169.2.1](../../docs/plans/169.2.1-core-unicode-decouple.md), 2026-06-19).

### Что

`std/prelude/core.nv` (группа `core` в [D371](#d371-prelude-control-attributes--no_prelude-prelude-allowshadow))
больше **не импортирует** `std.unicode`. Десять char-Unicode @методов
(`'a'.is_alphabetic()` и сиблинги) перенесены **обратно** в
`std/unicode/category.nv` ([D253](03-syntax.md#d253)); их доступность «без
явного `import std.unicode`» обеспечивается **resolver-инъекцией** (восстановлен
механизм Plan 159 Ф.4), а не `core`-импортом. `core` снова self-contained
(архитектурное правило «ZERO imports», D26/Plan 62).

### Контекст (баг)

[Plan 162 Ф.4](../../docs/plans/162-module-resolution.md) разместил char-@методы
в `prelude.core` и добавил `core.nv import std.unicode`. Это заставляло **любой**
частичный `#prelude(core, …)` тянуть весь folder-module `std.unicode` (14 файлов),
включая `normalize.nv::cps_to_str` с `consume sb = StringBuilder…`. Проверка
[D133](05-memory.md#d133) (consume-анализ на этапе type-check, **до** codegen/DCE)
видела инлайненный `cps_to_str`, в котором `sb` не-consumed — потому что
consume-методы `StringBuilder` живут в `collections`, которого частичный prelude
не подтягивает → объявление не подхвачено → `[D133-not-consumed] sb`. Это **не**
cross-module-резолв и **не** DCE-баг (DCE работает на codegen, после падения в
type-check): это **неполнота транзитивных зависимостей при частичном prelude +
полный type-check инлайненного кода** (корень `[M-169.2-prelude-partial-stdlib-graph]`).

### Решение

1. **Перенос методов.** 10 char-@методов (`is_alphabetic` / `is_numeric` /
   `is_alphanumeric` / `is_whitespace` / `is_uppercase` / `is_lowercase` /
   `is_control` / `general_category` / `to_uppercase` / `to_lowercase`) →
   из `core.nv` обратно в `std/unicode/category.nv`. Тела делегируют свободным
   предикатам/case-маппингам того же folder-module — импорт не нужен.
2. **`core` без unicode.** Убран `import std.unicode` из `core.nv`. Цикл
   `prelude.core → std.unicode → std.collections → prelude.core` разорван.
3. **Доступность без import — через resolver-инъекцию (НЕ facade-реэкспорт).**
   Восстановлен механизм Plan 159 Ф.4: резолвер сканирует entry-группу на
   *method-call*-селектор char-Unicode (`expr.is_alphabetic()`, помечен
   `@method:` в `lints::collect_expr`) и, если найден и `std.unicode` ещё не
   импортирован, инжектит `import std.unicode` в **пользовательский entry-модуль**
   (обычный, cycle-free путь — prelude→unicode→collections цикл не входится).
   Plan 159 Ф.1 reachability-DCE срезает неиспользуемые unicode-таблицы.
4. **Debug-импл вынесен из `core`.** `Option[T] @debug` / `Result[T,E] @debug`
   (`#impl(Debug)`, Plan 91.15 Ф.2) перенесены из `core.nv` в `protocols.nv`:
   они ссылаются на протокол `Debug` и sink-тип `Write` (оба в `protocols.nv`),
   поэтому при частичном `#prelude(core, runtime)` (без `protocols`) давали
   `E_IMPL_UNKNOWN_PROTOCOL`, как только маска D133 ушла. Размещение рядом с
   реализуемыми протоколами восстанавливает «ZERO imports» для `core`.

### Почему НЕ facade-реэкспорт

Утверждённая в плане формулировка предполагала `export import
std.unicode.{is_alphabetic, …}` в `std/prelude.nv`. Это **отклонено**: имена
методов **совпадают** с одноимёнными свободными функциями (`is_alphabetic(cp int)`,
`general_category(cp int)`, `to_uppercase(s str)`), а селектор реэкспорта
матчится по имени (`FnDecl.name`, без различения receiver) — реэкспорт вытащил бы
свободные функции в глобальный namespace prelude и **сломал opt-in-границу**,
закреплённую негативным тестом `plan152_3/neg/n_char_unicode_opt_in.nv`
(`general_category(0x41)` ДОЛЖЕН быть undefined без `import std.unicode`).
Resolver-инъекция различает method-call от free-call (тег `@method:`) и сохраняет
границу: 6/0 opt-in-негативов PASS.

### Граница / результат

- **Обычный код** (полный prelude): char-@методы доступны без import (инъекция);
  `general_category()`-результат всё ещё требует `import std.unicode.{Lu, …}` для
  использования вариантов `GeneralCategory` (паритет с до-169.2.1).
- **`core` сам**: не тянет unicode → `#prelude(core)` не тянет normalize/
  StringBuilder → D133 не падает; Debug-импл не тянет protocols → не падает.
- **partial `#prelude(core)`**: char-@методы недоступны (unicode не подтянут),
  но код unicode туда не инлайнится → ошибки нет (ожидаемо для урезанного prelude).
- **Остаточный плана107-FAIL** (`prelude_core_attr`/`prelude_multi_attr` CC-FAIL
  `must use 'struct' tag … Nova_StringBuilder`): отдельный, до-существующий gap
  `runtime → collections` — `runtime.unreachable` использует interp-string
  (`"unreachable: ${reason}"`), который лоуерится в `Nova_StringBuilder`, чей
  typedef частичный `#prelude(core, runtime)` не подтягивает. Вне scope 169.2.1
  (та чинит ось `core → unicode`); followup `[M-169.2.1-runtime-stringbuilder-partial]`.

### Связь

- [D371](#d371-prelude-control-attributes--no_prelude-prelude-allowshadow) — prelude-атрибуты; D308 чинит частичный `#prelude(core, …)`.
- [D253](03-syntax.md#d253) — `std/unicode` API; char-@методы возвращены сюда.
- [D133](05-memory.md#d133) — consume-анализ (type-check, до DCE) — точка падения.
- [D26](08-runtime.md#d26) — prelude; `core` self-contained «ZERO imports».
- [Plan 159 Ф.4](../../docs/plans/159-reachability-dce.md) — resolver-инъекция (восстановлена).
- [Plan 162 Ф.4](../../docs/plans/162-module-resolution.md) — заменённый подход (хост в core).
- [Plan 169.2.1](../../docs/plans/169.2.1-core-unicode-decouple.md) — реализация.

---

## D134. Symbol mangling v0 — C-имена свободных функций

**Статус:** принято, реализовано ([Plan 81](../../docs/plans/81-module-resolution-hardening.md) Ф.6).

**Контекст.** Nova компилируется в C. Свободная функция пользователя
эмитилась как C-функция `nova_fn_<name>` — **без пути модуля**. Глобальный
C-namespace без стабильной схемы: имя символа зависело от порядка
регистрации overload'ов (первый получал «голое» имя) — т.е. C-имя
функции могло **меняться** в зависимости от набора импортов. Две функции
с одним именем в разных модулях — потенциальная коллизия линковки.

**Решение.** Версионированная схема mangling **v0**: C-имя свободной
функции кодирует путь объявляющего модуля.

```
nova_fn_  <L1><seg1>  <L2><seg2>  …  <Ln><name>
```

- Префикс `nova_fn_` — **зарезервирован**: не пересекается с
  runtime-символами (`nova_str_*`, `nova_int_*`, `nova_alloc`, …) и с
  mangled-методами (`Nova_<Type>_method_*`).
- Каждый сегмент пути модуля и имя функции кодируются как
  `<десятичная-длина><идентификатор>`. Length-prefix **однозначен**:
  Nova-идентификаторы не начинаются с цифры, поэтому граница «число
  длины ↔ идентификатор» определяется без разделителя (разделитель `_`
  был бы неоднозначен — `_` встречается в snake_case-именах модулей).
- Результат — корректный C-идентификатор (`[A-Za-z_][A-Za-z0-9_]*`),
  ASCII-only (лексер Nova ASCII-only — punycode не нужен).

**Пример.** Функция `want_int` в модуле `nova_tests.plan79.assign` →
`nova_fn_10nova_tests6plan796assign8want_int`.

**Перегрузки.** D84-overload'ы одного имени дополнительно различаются
param-type-суффиксом поверх mangled base (как и раньше).
**Мономорфизация.** Mono'д generic-инстансы — кодирование type-аргументов
поверх mangled base (`compute_mono_name`).

**Лимит длины.** При превышении безопасного порога C-идентификатора
(240 символов) — усечение до 216 + суффикс `_h<FNV1a-32-hex>`
(сохраняет уникальность).

**Exempt (не mangled'ятся).** Runtime/`external`-функции (`builtins.nv`
registry) и ABI-символы — FFI/ABI-поверхность, остаются с текущими
именами. Синтетический entry `nova_fn_main_impl` и closure-type
адаптеры (`nova_fn_vi`, `nova_fn_ii`, …) — не пользовательские функции,
exempt. Функции, чей модуль не определён (peer_files не заполнены) —
fallback на legacy `nova_fn_<name>`.

**Почему «v0».** Схема версионирована: будущие ревизии (например,
кодирование сигнатур, `nova demangle` для стек-трейсов) — отдельные
версии. v0 фиксирует базовый инвариант: **стабильное, не зависящее от
набора импортов, бесколлизионное C-имя с путём модуля**.

### Связь

- [Plan 81](../../docs/plans/81-module-resolution-hardening.md) Ф.6 — реализация.
- [D84](08-runtime.md#d84) — overload-резолюция (param-суффикс).
- [Plan 48](../../docs/plans/48-closures-in-generics.md) — mono-кодирование.
- [Plan 03](../../docs/plans/03-package-ecosystem-roadmap.md) — multi-crate
  будущее, где модульный mangling строго обязателен.

---

## D369. Межпакетный импорт — только через объявленную зависимость
<a name="current-d369"></a>
<!-- feature: modules; revised-by: -; revises: - -->

**Статус:** принято, реализовано ([Plan 03.1](../../docs/plans/03.1-path-git-dependencies.md) Ф.3).

**Контекст.** Первый сегмент import-пути — имя пакета ([D29](#d29-модули-и-импорты)).
До [Plan 03.1](../../docs/plans/03.1-path-git-dependencies.md) резолвер
искал модули по repo-root: модуль **любого** пакета в дереве находился
неявно. В monorepo это значило, что член workspace мог импортировать
другого члена, **не объявляя** зависимости от него. Looseness: неявный
dependency-граф, засорённый namespace, нет единой точки для версии и
ограничений зависимости.

**Решение.** Импорт, чей первый сегмент резолвится в файл **другого
пакета** (иной корень `nova.toml`), требует, чтобы этот пакет был
**явно объявлен** в `[dependencies]` импортирующего пакета.

- **Workspace-членство само по себе импортируемости не даёт** (модель
  Cargo, не Go). `[workspace] members` группирует пакеты для сборки и
  единого `nova.lock` — но `import` между ними всё равно проходит через
  `[dependencies]` (обычно `{ path = "..." }`).
- **`std` — неявное исключение:** стандартная библиотека доступна без
  записи в `[dependencies]` (как Rust `std`). Машинерия D369 — для
  **не-`std`** пакетов.
- Импорт чужого пакета мимо `[dependencies]` — **ошибка компиляции** с
  указанием обоих пакетов и подсказкой объявить зависимость.
- Внутри своего пакета межмодульный импорт не затронут: путь от корня
  пакета либо относительный `./` / `../` ([D29](#d29-модули-и-импорты)
  rev-4) — `package_root_of` тот же.
- `internal/`-граница ([D29](#d29-модули-и-импорты) rule H) соблюдается
  и через границу пакета: `dep.internal.*` снаружи недоступен.

**Почему.**

- **Explicit dependency-граф — AI-first.** Откуда взялся импортируемый
  символ — видно прямо в манифесте, без сканирования дерева. Агент
  (и человек) читает `[dependencies]` и знает полную внешнюю поверхность.
- **Гигиена namespace.** Член workspace, от которого ты не зависишь, не
  должен быть случайно импортируемым — иначе любой пакет «видит» все
  остальные.
- **Единая точка истины.** Версия, `forbid`-ограничения (capability-
  confined deps, Plan 03.4), effect-surface зависимости — привязаны к
  одной записи `[dependencies]`.

**Коллизия имён.** Объявленная зависимость и локальный модуль с
одинаковым первым сегментом — выигрывает зависимость (объявление
явное). Имя `std` в `[dependencies]` запрещено (зарезервировано).
Дубликат имени зависимости — ошибка конфигурации.

### Связь

- [D78](#d78-package-tooling-novatoml-novalock-registry-chain-workspace)
  — `nova.toml` / `[dependencies]` / workspace; D369 фиксирует **правило
  видимости** межпакетного импорта поверх формата D78.
- [D29](#d29-модули-и-импорты) — модули, импорты, `internal/` rule H,
  относительные импорты.
- [Plan 03.1](../../docs/plans/03.1-path-git-dependencies.md) — реализация
  (`lookup_dependency` + ужесточение repo-root резолва).
- [Plan 84](../../docs/plans/84-relative-imports.md) — относительные
  импорты package-scoped; межпакетное — всегда полный путь.

---

## D139. Version-диапазоны git-зависимостей — резолв по тегам репозитория

**Статус:** принято, реализовано ([Plan 03.2](../../docs/plans/03.2-version-resolution.md)).

**Контекст.** [Plan 03.1](../../docs/plans/03.1-path-git-dependencies.md)
дал `git`-зависимости с **точным пином** (`rev`/`tag`/`branch`). Но
точечный пин — это ручное управление: чтобы получить багфиксы, надо
вручную менять `tag`. Нужны **semver-диапазоны** (`^1.2`) — и
**resolver**, выбирающий согласованные версии для всего дерева. До
центрального registry ([Plan 03.3](03-package-ecosystem-roadmap.md))
неоткуда взять «вселенную версий» пакета.

**Решение.** `git`-зависимость принимает пин-форму
`{ git = "URL", version = "<semver-диапазон>" }` (взаимоисключающую с
`rev`/`tag`/`branch`).

- **Вселенная версий — semver-теги репозитория.** Тег `v1.2.0` либо
  `1.2.0` (префикс `v` опционален) парсится как semver; не-semver теги
  игнорируются. Среди подходящих диапазону выбирается **наибольший**.
- **Диапазоны** (semver 2.0.0): `^1.2`, `~1.2.3`, `>=1.0, <2.0`,
  `1.2.*`, `*`, `=1.2.3`; голая `1.2.3` ≡ `^1.2.3` (конвенция Cargo).
  Pre-release-версии вне диапазонов по умолчанию (паритет с Cargo).
- **Резолвер** — корректный backtracking (DFS, highest-version-first,
  распространение ограничений, откат при конфликте): транзитивно
  согласованный набор версий (одна версия пакета на всё дерево);
  при неразрешимости — диагностируемый конфликт. *Не* полный PubGrub:
  CDCL-обучение (оптимизация для больших графов) — followup
  registry-эры; backtracking корректен и полон для git-tag-масштаба.
- **`nova.lock`** фиксирует `version` (выбранная semver) рядом с
  `commit` → воспроизводимость: повторная сборка не двигает версию,
  даже если upstream появился новый тег. `nova update` пере-резолвит;
  `nova update --precise NAME@VERSION` — точная фиксация.

**Почему теги, а не registry.** Источник версий абстрагирован
(`DependencyProvider`): git-теги — то, что доступно **без**
registry-инфраструктуры. Registry ([Plan 03.3](03-package-ecosystem-roadmap.md))
подключит свой источник к тому же резолверу. Cargo для `git`-deps
диапазонов не даёт (только точечный пин) — Nova здесь строго мощнее:
`git`-зависимость может «жить на ветке версий», а не на фиксированном
теге, сохраняя воспроизводимость через lock.

### Связь

- [D78](#d78-package-tooling-novatoml-novalock-registry-chain-workspace)
  — `nova.toml` / `nova.lock` / «Resolution»; D139 — реализованный
  срез резолюции версий.
- [D369](#d369-межпакетный-импорт--только-через-объявленную-зависимость)
  — межпакетный импорт через `[dependencies]`; D139 добавляет в
  `[dependencies]` версионную форму.
- [Plan 03.2](../../docs/plans/03.2-version-resolution.md) — реализация
  (`semver.rs`, `resolver.rs`, `git_cache::list_versions`).
- Ориентир: Cargo (semver, caret/tilde, pre-release-policy; PubGrub).

---

## D140. Effect-aware зависимости — effect-surface и `forbid` на границе

**Статус:** принято, реализовано ([Plan 03.4](../../docs/plans/03.4-effect-aware-tooling.md)).

**Контекст.** Nova трекает **эффекты в типах** ([D62](04-effects.md#d62)).
Это даёт менеджеру пакетов то, чего не может ни Cargo, ни Go: в Cargo/npm
узнать, что зависимость ходит в сеть, **невозможно** без аудита кода —
supply-chain-атаки годами этим пользуются (внезапная сетевая активность
в патч-релизе). Раз эффекты уже в сигнатурах — менеджер обязан их
использовать.

**Решение.** Три effect-aware-механизма поверх `[dependencies]`:

- **effect-surface** — агрегированный effect-row **публичного** API
  пакета: объединение эффектов всех `export`-функций. D28 (public fn
  объявляет эффекты явно) делает surface точной **by construction** —
  без межпроцедурного анализа. `nova info <pkg>` показывает surface +
  разбивку «эффект → какие функции его вносят» (видно *откуда* `Net`).
- **effect-diff** — разница effect-surface двух версий.
  `nova info <new> --diff <old>` → добавленные/убранные эффекты.
  Появление `Net`/`Fs` в minor/patch-релизе ранее «чистого» API —
  **supply-chain red flag**; `--fail-on-new` даёт CI-gate.
- **capability-confined deps** — `[dependencies] foo = { …,
  forbid = ["Net", "Fs"] }`: компилятор при сборке вычисляет
  effect-surface зависимости и **падает**, если она содержит
  запрещённый эффект. Песочница на уровне **типов**, не рантайма —
  строго сильнее Deno-permissions (те рантаймовые, ловят нарушение
  только при исполнении).

**Почему.** Эффект-система уже оплачена языком ([D62](04-effects.md#d62));
effect-surface — её «бесплатное» применение в tooling'е. Это превращает
экосистему из «догнать Cargo» в «структурно безопаснее Cargo по
supply-chain» ([Plan 03](../../docs/plans/03-package-ecosystem-roadmap.md) §4).

**Граница.** Surface — по **объявленным** эффектам публичных сигнатур;
приватные функции в неё не входят (внешнему потребителю невидимы).
`forbid` здесь — на **границе зависимости** (что дозволено пакету-
зависимости), в отличие от [D63](04-effects.md#d63) `forbid { }` —
блока в коде. effect-diff registry-эры (effect-surface в `nova.lock` /
в метаданных registry) — [Plan 03.3](../../docs/plans/03-package-ecosystem-roadmap.md)+.

### Связь

- [D62](04-effects.md#d62) — эффекты в сигнатурах; фундамент D140.
- [D63](04-effects.md#d63) — `forbid { }`-блок в коде; D140 переносит
  `forbid` на границу зависимости.
- [D78](#d78-package-tooling-novatoml-novalock-registry-chain-workspace)
  — `[dependencies]`; D140 добавляет туда `forbid`-поле.
- [Plan 03.4](../../docs/plans/03.4-effect-aware-tooling.md) — реализация
  (`effect_surface.rs`, `nova info`).
- [Plan 45](../../docs/plans/45-nova-doc.md) — `effect_matrix` (`nova doc`)
  — источник per-fn эффектов.

## D471. `[ffi] cxx` — пакет, линкующийся с библиотекой на C++

**Статус:** принято 2026-09-09, реализуется (заказ владельца; носитель — пакет
`nova-duckdb`).

**Контекст.** Статический архив на C++ **не несёт свою стандартную библиотеку**.
MSVC подхватывает её по указаниям внутри объектных файлов; в ELF-цепочках таких
указаний нет, и стандартную библиотеку добавляет **драйвер** — но только если его
позвали как `g++`/`clang++`, а не как `gcc`/`clang`. Nova зовёт C-драйвер всегда:
понятия C++ в компиляторе не было вовсе (проверено 2026-09-09 — ни `c++`, ни
`stdc++` в `link_prep.rs`; драйвер выбирается через `ToolchainPref`, и все три
варианта C-шные).

Замер, породивший блок: `nova-duckdb` зелен на Windows (21/21) и красен на Linux
— каждый символ `duckdb_*` неразрешён, и отказ указывает на код пользователя, а не
на причину.

**Решение.** Шестой ключ секции `[ffi]`:

```toml
[ffi]
libs = ["duckdb_static"]
cxx = true
```

`cxx = true` означает: **линковка идёт через C++-драйвер**. `clang` → `clang++`,
`gcc` → `g++`; на MSVC поведение прежнее. По умолчанию `false` — ни один
существующий пакет не меняет поведения.

**Почему флаг, а не список библиотек по системам.** Рассматривался вариант
`libs.linux = ["stdc++"]` и отвергнут по трём причинам.

1. **`cxx` — правда о библиотеке, а список — правда о платформе.** «Этот пакет
   линкуется с C++» есть свойство зависимости; «на Linux добавь `stdc++`» —
   следствие, которое инструментальная цепочка знает лучше автора пакета и знает
   по-разному на разных дистрибутивах.
2. **Список исключений растёт, понятие — нет.** Сегодня Linux, завтра macOS,
   послезавтра MinGW против MSVC; каждый автор пакета выводит заново то, что
   система уже знает.
3. **Список порождает МОЛЧАЛИВЫЙ отказ.** `stdc++`, дописанный в `libs`, на
   Windows не находится, и `first_missing_ffi_lib` уводит пакет в
   `SkipReason::FfiLibNotFound` — то есть лечение одной поломки заводит другую,
   причём беззвучную (реестр 221.1 №1055 — тот же корень).

**Отсутствие драйвера — громкий отказ, а не тихий откат.** Если `cxx = true`, а
C++-драйвера нет ни рядом с C-драйвером, ни в `PATH`, сборка **останавливается с
диагностикой, называющей искомое имя**. Молчаливый откат на C-драйвер даёт стену
неразрешённых символов, указывающую на код пользователя, — ровно тот отказ, из-за
которого этот блок и написан.

**Граница.** Блок НЕ вводит ни компиляции `.cpp` в составе пакета, ни выбора
версии стандарта C++, ни флагов вида `-std=c++17`: `c_shims` остаются C. Речь
только о **драйвере на шаге линковки**. Компиляция C++-исходников — отдельный
вопрос, и его этот блок сознательно не решает.

### Связь

- [D214](#d214) — секция `[ffi]`, куда добавляется ключ.
- Реестр 221.1 №1055 — разбор `nova.toml` построчно; `cxx` булев и потому этой
  ямы не касается, но живёт в той же секции.
