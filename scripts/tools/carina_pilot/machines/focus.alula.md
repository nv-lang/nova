# Machine: CarinaFocus

- machine: CarinaFocus
- revision: 2
- alula_version: 0.35
- language: en

## Tools

```
input_text(key str) volatile -> str
measure(key str) volatile -> int
dispatch(job str) acting
```

## Functions

```
bit(n int) -> bool => n == 0 || n == 1
choose(reason str) -> str => concat(reason, "Выбери один ближайший к выдаче C актуализированный пример и закрепи его.")
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| key | str | "" | — |
| file | str | "" | — |
| cause | str | "" | — |
| required | str | "" | — |
| message | str | "" | — |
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
| operator_id = input_text("owner")<br>key = input_text("key")<br>file = input_text("file")<br>cause = input_text("cause")<br>pinned = measure("pinned")<br>emitted = measure("emitted")<br>external = measure("external")<br>valid = measure("valid") | Decide |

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
| pinned == 0 | message = choose("")<br>owner = operator_id | Choose |
| emitted == 1 | message = choose("Выдача C подтверждена для ${key} (${file}). ")<br>owner = operator_id | Completed |
| external == 1 | message = choose("Для ${key} подтверждена внешняя зависимость. ${cause} ")<br>owner = operator_id | Deferred |
| else | required = key<br>message = "Продолжай ${key} (${file}) до выдачи C. ${cause}"<br>owner = operator_id | Keep |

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
