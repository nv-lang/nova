# Machine: CarinaSeries

- machine: CarinaSeries
- revision: 12
- alula_version: 0.38
- language: en

## Types

```alula
QueueRow { key str, outcome str, loss str, resolution str }
```

## Tools

```
queue_snapshot() volatile -> []QueueRow
input_text(key str) volatile -> str
probe_status(id str, base str, head str) acting -> int
measure(key str) volatile -> int
dispatch(job str) acting
```

## Functions

```
listed(keys []str, k str) -> bool => length(keys.filter{|item| item == k}) > 0
bit(n int) -> bool => n == 0 || n == 1
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| snapshot | []QueueRow | [] | — |
| held | []str | [] | — |
| rejected | []str | [] | — |
| released | []str | [] | — |
| alternate | str | "" | — |
| blocked | str | "" | — |
| conflict | str | "" | — |
| work | str | "" | — |
| repair | str | "" | — |
| review | str | "" | — |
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
| initial = measure("initial")<br>idle = measure("idle")<br>failed = measure("failed")<br>stop = measure("stop")<br>once = measure("once")<br>observed = measure("observed")<br>work = input_text("independent")<br>decision = input_text("decision")<br>missing = input_text("missing")<br>ready = measure("ready")<br>advanced = measure("advanced")<br>ancestor = measure("ancestor")<br>covered = measure("covered")<br>receipt = measure("receipt")<br>source_kind = input_text("source")<br>repair = input_text("repair")<br>review = input_text("review")<br>conflict = input_text("conflict")<br>blocked = input_text("blocked")<br>alternate = input_text("alternate")<br>accepted = input_text("accepted")<br>snapshot = queue_snapshot()<br>held = snapshot.filter{\|r\| r.resolution == "-"}.map{\|r\| r.key}<br>rejected = snapshot.filter{\|r\| r.outcome == "reject" && r.loss == "0"}.map{\|r\| r.key}<br>released = snapshot.filter{\|r\| r.resolution != "" && r.resolution != "-"}.map{\|r\| r.key} | Inputs |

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
| source_kind == "git" && observed == 1 && once == 0 && ready == 1 && work == "completed" && covered == 0 && accepted == "" && missing == "" && listed(["", "architecture"], review) && conflict == "" && listed(["ReadyForIntegrator", "MeasurementVerified"], decision) | | Independent |
| source_kind == "git" && observed == 1 && once == 0 && ready == 1 && work == "ready" && covered == 0 && accepted == "" && missing == "" && (review == "" \|\| (review == "architecture" && (decision == "ReviewBlocked" \|\| decision == "Refused"))) && conflict == "" | | Backlog |
| source_kind == "git" && observed == 1 && once == 0 && ready == 1 && covered == 0 && accepted == "" && missing == "" && conflict == "" && work == "" && review == "architecture" && listed(["ReviewBlocked","Refused"], decision) && repair == "verified" | | RepairReview |
| idle == 0 \|\| observed == 0 | | Wait |
| once == 1 | | Finish |
| else | | Acceptance |

### Backlog — fork

| Condition | Actions | To |
|---|---|---|
| listed(["ReviewBlocked","Refused","ReviewExhausted","Replan","NoDelta","TransportFailure","BatchExhausted","VerificationFailed"], decision) | | Independent |
| idle == 0 | | Wait |
| else | | Acceptance |

### Acceptance — fork

| Condition | Actions | To |
|---|---|---|
| review == "architecture" && source_kind == "git" && ready == 1 && accepted == "" && covered == 0 && missing == "" && (decision == "Replan" \|\| decision == "ReviewExhausted") | | ResumeReview |
| review == "external" | | Review |
| decision == "ReviewBlocked" | notice = "ReviewBlocked. Проверка прервана. Координатор сверяет run/decision и журнал этапа до новой выдачи. Самосборка закрыта." | Wait |
| decision == "Refused" | notice = "Refused. Решение отклонено. Координатору переданы замечания в deferred.tsv. Повтор прежней дельты закрыт." | Wait |
| decision == "Replan" | notice = "Replan. Жду исправленный план architecture.ready на прежнем SHA. Замечания сохранены в deferred.tsv." | Wait |
| decision == "NoDelta" | notice = "Пауза. Исполнитель сдал отчёт без изменений. Новых заданий не выдаю." | Wait |
| decision == "BatchExhausted" | notice = "Обе попытки объединения исчерпаны. Итог партии — BatchExhausted." | Wait |
| decision != "" && decision != "ReadyForIntegrator" | notice = "Пауза. Партия не принята. Причина и этап указаны в журнале партии." | Wait |
| ready == 0 \|\| decision == "" | notice = "Пауза. Пока нет решения о готовности партии." | Wait |
| missing != "" | notice = concat("Переход приостановлен. В коммитах нет файла кандидата ", missing) | Wait |
| source_kind == "git" | base = input_text("base")<br>head = input_text("head")<br>accepted = input_text("accepted") | Revision |
| else | | Proof |

### Review — fork

| Condition | Actions | To |
|---|---|---|
| source_kind != "git" \|\| ready != 1 \|\| covered != 0 \|\| missing != "" | | Wait |
| decision != "TransportFailure" && decision != "NoDelta" | | Wait |
| accepted != "" \|\| conflict != "" | | Wait |
| blocked == "" \|\| alternate == "" | | Wait |
| !listed(held, blocked) \|\| listed(held, alternate) \|\| !listed(rejected, alternate) \|\| !listed(rejected, blocked) | | Wait |
| blocked == alternate | | Wait |
| else | notice = "Внешнее препятствие проверено. Продолжаю независимую работу без приёмки отложенной партии." | Park |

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

### Independent — end
- On entry: dispatch("Independent")

### RepairReview — end
- On entry: dispatch("RepairReview")

### ResumeReview — end
- On entry: dispatch("ResumeReview")

### Wait — end
- On entry: dispatch("Wait")

### Finish — end
- On entry: dispatch("Finish")

### Park — end
- On entry: dispatch("Park")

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
| Independent | true | Response("Independent") |
| RepairReview | true | Response("RepairReview") |
| ResumeReview | true | Response("ResumeReview") |
| Wait | true | Response("Wait") |
| Finish | true | Response("Finish") |
| Park | true | Response("Park") |
| Next | true | Response("Next") |
