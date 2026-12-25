# Machine: CarinaFocus

- machine: CarinaFocus
- revision: 9
- alula_version: 0.35
- language: en

## Types

```alula
QueueRow { key str, outcome str, loss str, resolution str }
```

## Tools

```
queue_snapshot() volatile -> []QueueRow
input_text(key str) volatile -> str
measure(key str) volatile -> int
dispatch(job str) acting
```

## Functions

```
listed(keys []str, k str) -> bool => length(keys.filter{|item| item == k}) > 0
bit(n int) -> bool => n == 0 || n == 1
choose(reason str) -> str => concat(reason, "Выбери один ближайший к выдаче C актуализированный пример и закрепи его.")
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| snapshot | []QueueRow | [] | — |
| held | []str | [] | — |
| rejected | []str | [] | — |
| released | []str | [] | — |
| alternate | str | "" | — |
| resume | str | "" | — |
| park | str | "" | — |
| key | str | "" | — |
| file | str | "" | — |
| cause | str | "" | — |
| required | str | "" | — |
| message | str | "" | — |
| package_result | str | "" | — |
| package_key | str | "" | — |
| package_path | str | "" | — |
| package_count | int | -1 | — |
| native_gate | str | "" | — |
| native_key | str | "" | — |
| native_path | str | "" | — |
| operator_id | str | "" | — |
| owner | str | "" | — |
| pinned | int | -1 | — |
| emitted | int | -1 | — |
| external | int | -1 | — |
| valid | int | -1 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| package_result = input_text("package_result")<br>package_key = input_text("package_key")<br>package_path = input_text("package_path")<br>package_count = measure("package_count")<br>native_gate = input_text("native_gate")<br>native_key = input_text("native_key")<br>native_path = input_text("native_path")<br>operator_id = input_text("owner")<br>key = input_text("key")<br>file = input_text("file")<br>cause = input_text("cause")<br>pinned = measure("pinned")<br>emitted = measure("emitted")<br>external = measure("external")<br>valid = measure("valid")<br>park = input_text("blocked")<br>snapshot = queue_snapshot()<br>held = snapshot.filter{\|r\| r.resolution == "-"}.map{\|r\| r.key}<br>rejected = snapshot.filter{\|r\| r.outcome == "reject" && r.loss == "0"}.map{\|r\| r.key}<br>released = snapshot.filter{\|r\| r.resolution != "" && r.resolution != "-"}.map{\|r\| r.key}<br>resume = released.filter{\|k\| listed(rejected, k) && !listed(held, k)}.fold("", \|prior, k\| if prior == "" { k } else { prior })<br>alternate = input_text("alternate") | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| valid != 1 | | Fault |
| !bit(pinned) | | Fault |
| !bit(emitted) | | Fault |
| !bit(external) | | Fault |
| emitted == 1 && external == 1 | | Fault |
| pinned == 0 && emitted == 1 | | Fault |
| pinned == 0 && external == 1 | | Fault |
| operator_id != "" && pinned == 1 && (key == "" \|\| file == "") | | Fault |
| park != "" | | Queue |
| (native_key == "") != (native_path == "") | | Fault |
| native_key != "" | required = native_key<br>message = "Нативная приёмка ${native_key} (${native_path}). Удерживай пример до успешной линковки, запуска и проверки результата. Выдачи C недостаточно."<br>owner = operator_id | Keep |
| emitted == 1 && native_gate == "NativeGatePassed" && package_result != "" | | Packages |
| emitted == 1 && native_gate == "NativeGatePassed" | message = "Приёмка исполняемых примеров пройдена. Переходи к проверке 18 внешних пакетов и оставшихся условий выпуска. Для контроля регрессий оставь в plan/focus ключ ${key}. Сохрани новый отчёт --native в native.decision и сверяй его с предыдущей партией."<br>owner = operator_id | Completed |
| emitted == 1 && resume != "" | required = resume<br>message = concat("Блокер снят. Вернись к примеру ", required)<br>owner = operator_id | Keep |
| emitted == 1 && length(held) > 0 && length(rejected.filter{\|k\| !listed(held, k)}) > 0 | required = rejected.filter{\|k\| !listed(held, k)}.fold("", \|prior, k\| if prior == "" { k } else { prior })<br>message = concat("Независимый пример вне очереди блокировок ", required)<br>owner = operator_id | Keep |
| pinned == 0 | message = choose("")<br>owner = operator_id | Choose |
| emitted == 1 | message = choose("Выдача C подтверждена для ${key} (${file}). ")<br>owner = operator_id | Completed |
| external == 1 | message = choose("Для ${key} подтверждена внешняя зависимость. ${cause} ")<br>owner = operator_id | Deferred |
| else | required = key<br>message = "Продолжай ${key} (${file}) до выдачи C. ${cause}"<br>owner = operator_id | Keep |

### Packages — fork

| Condition | Actions | To |
|---|---|---|
| package_result == "PackageGatePassed" && package_count == 18 && package_key == "" | message = "Все 18 исходов подтверждены. Проверь оставшиеся условия выпуска 0.2.5, включая самосборку Linux и Windows без Oracle. Сохрани контроль ${key} в plan/focus." <br>owner = operator_id | Completed |
| package_count < 0 \|\| package_count >= 18 \|\| package_key == "" \|\| package_path == "" | | Fault |
| package_result == "Regression" \|\| package_result == "FalseAccept" | message = "Устрани потерю или ложный допуск ${package_key} (${package_path}). Решение ${package_result}. Подтверждено ${package_count}/18. Сохрани ${key} в plan/focus для контроля." <br>owner = operator_id | Completed |
| package_result == "Repair" | message = "Пакет для сверки ${package_key} (${package_path}), принято ${package_count} из 18. До раздачи обязательно собери portfolio.json по README «Две очереди», выполни --snapshot machines/portfolio/select.alula.md registry/series.md и сохрани portfolio.decision. План определяет CarinaPortfolio. Веди обе очереди параллельно, учитывай внешние причины отдельно. До раздачи распредели весь портфель по файлам. Включай все совместимые классы обеих очередей. Для CarinaWorkload передай полный portfolio, проверенные included и остаток queue. При Gather продолжай на том же SHA без самосборки. Сохрани ${key} в plan/focus. После замеров пересчитай обе очереди." <br>owner = operator_id | Completed |
| else | | Fault |

### Queue — fork

| Condition | Actions | To |
|---|---|---|
| pinned != 1 \|\| emitted != 0 \|\| external != 0 | | Fault |
| !listed(held, park) \|\| listed(held, alternate) \|\| !listed(rejected, alternate) | | Fault |
| park != key \|\| alternate == "" \|\| alternate == key | | Fault |
| else | required = alternate<br>message = concat("Отложена без приёмки задача ", key, ". Продолжай независимый пример ", required)<br>owner = operator_id | Deferred |

### Choose — end
- On entry: dispatch("Choose")

### Keep — end
- On entry: dispatch("Keep")

### Completed — end
- On entry: dispatch("Completed")

### Deferred — end
- On entry: dispatch("Deferred")

### Fault — end
- On entry: dispatch("Fault")

## Output

- Result: str

| end | when | response |
|---|---|---|
| Choose | true | Response("Choose") |
| Keep | true | Response("Keep") |
| Completed | true | Response("Completed") |
| Deferred | true | Response("Deferred") |
| Fault | true | Response("Fault") |
