# Machine: CarinaSeries

- machine: CarinaSeries
- revision: 4
- alula_version: 0.35
- language: en

## Tools

```
input_text(key str) volatile -> str
probe_status(id str, base str, head str) acting -> int
measure(key str) volatile -> int
dispatch(job str) acting
```

## Functions

```
bit(n int) -> bool => n == 0 || n == 1
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| source_kind | str | "" | — |
| base | str | "" | — |
| head | str | "" | — |
| accepted | str | "" | — |
| status | int | -1 | — |
| initial | int | -1 | — |
| idle | int | -1 | — |
| failed | int | -1 | — |
| stop | int | -1 | — |
| once | int | -1 | — |
| observed | int | -1 | — |
| decision | str | "" | — |
| missing | str | "" | — |
| notice | str | "" | — |
| ready | int | -1 | — |
| advanced | int | -1 | — |
| ancestor | int | -1 | — |
| covered | int | -1 | — |
| receipt | int | -1 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| initial = measure("initial")<br>idle = measure("idle")<br>failed = measure("failed")<br>stop = measure("stop")<br>once = measure("once")<br>observed = measure("observed")<br>decision = input_text("decision")<br>missing = input_text("missing")<br>ready = measure("ready")<br>advanced = measure("advanced")<br>ancestor = measure("ancestor")<br>covered = measure("covered")<br>receipt = measure("receipt")<br>source_kind = input_text("source") | Inputs |

### Inputs — fork

| Condition | Actions | To |
|---|---|---|
| stop == 1 | | Stop |
| source_kind == "" | | Lifecycle |
| source_kind != "git" | | Fault |
| receipt != -1 \|\| advanced != -1 \|\| ancestor != -1 | | Fault |
| else | receipt = 0<br>advanced = 0<br>ancestor = 0 | Lifecycle |

### Lifecycle — fork

| Condition | Actions | To |
|---|---|---|
| !bit(initial) \|\| !bit(idle) \|\| !bit(failed) \|\| !bit(stop) \|\| !bit(once) \|\| !bit(observed) \|\| !bit(ready) \|\| !bit(advanced) \|\| !bit(ancestor) \|\| !bit(covered) \|\| !bit(receipt) | | Fault |
| failed == 1 | | Fault |
| initial == 1 && idle == 0 | | Busy |
| initial == 1 | | Start |
| idle == 0 \|\| observed == 0 | | Wait |
| once == 1 | | Finish |
| else | | Acceptance |

### Acceptance — fork

| Condition | Actions | To |
|---|---|---|
| decision == "NoDelta" | notice = "Пауза. Исполнитель сдал отчёт без изменений. Новых заданий не выдаю." | Wait |
| decision != "" && decision != "ReadyForIntegrator" | notice = concat("Пауза. Итог партии — ", decision) | Wait |
| ready == 0 \|\| decision == "" | notice = "Пауза. Пока нет решения о готовности партии." | Wait |
| missing != "" | notice = concat("Переход приостановлен. В коммитах нет файла кандидата ", missing) | Wait |
| source_kind == "git" | base = input_text("base")<br>head = input_text("head")<br>accepted = input_text("accepted") | Revision |
| else | | Proof |

### Revision — fork

| Condition | Actions | To |
|---|---|---|
| head == "" \|\| head != accepted | | Proof |
| base == head | receipt = 1 | Proof |
| else | receipt = 1<br>advanced = 1<br>status = probe_status("git.ancestor", base, head) | History |

### History — fork

| Condition | Actions | To |
|---|---|---|
| status == 0 | ancestor = 1 | Proof |
| status == 1 | | Proof |
| status == 256 | notice = "Пауза. Истекло время проверки истории Git." | Wait |
| else | notice = "Пауза. Git не смог проверить историю коммитов." | Wait |

### Proof — fork

| Condition | Actions | To |
|---|---|---|
| receipt == 0 | notice = "Жду подтверждения приёмки текущей ревизии." | Wait |
| advanced == 0 | notice = "Пауза. После начала партии нет новых коммитов." | Wait |
| ancestor == 0 | notice = "Пауза. Текущая ветка не содержит исходной ревизии партии." | Wait |
| covered == 0 | notice = "Пауза. Перенос кандидата в ветку не подтверждён." | Wait |
| else | | Next |

### Stop — end
- On entry: dispatch("Stop")

### Fault — end
- On entry: dispatch("Fault")

### Busy — end
- On entry: dispatch("Busy")

### Start — end
- On entry: dispatch("Start")

### Wait — end
- On entry: dispatch("Wait")

### Finish — end
- On entry: dispatch("Finish")

### Next — end
- On entry: dispatch("Next")

## Output

- Result: str

| end | when | response |
|---|---|---|
| Stop | true | Response("Stop") |
| Fault | true | Response("Fault") |
| Busy | true | Response("Busy") |
| Start | true | Response("Start") |
| Wait | true | Response("Wait") |
| Finish | true | Response("Finish") |
| Next | true | Response("Next") |
