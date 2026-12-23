# Machine: CarinaCycle

- machine: CarinaCycle
- revision: 3
- alula_version: 0.35
- language: en

## Tools

```
task_count() volatile -> int
perform(stage str, slot int, attempt int, wave int) acting -> int
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| total | int | 0 | — |
| slot | int | 1 | — |
| attempt | int | 1 | — |
| wave | int | 1 | — |
| cleanup | int | 0 | — |
| status | int | 0 | — |
| result_code | int | 2 | — |

## States

- Initial state: ReadPlan

### ReadPlan — operation

| Actions | To |
|---|---|
| total = task_count() | Validate |

### Validate — fork

| Condition | Actions | To |
|---|---|---|
| total < 1 | | InvalidPlan |
| total > 25 | | InvalidPlan |
| else | status = perform("assign", slot, attempt, wave) | FanOut |

### FanOut — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | | TransportFailure |
| slot < total | slot = slot + 1<br>status = perform("assign", slot, attempt, wave) | FanOut |
| else | slot = 1<br>status = perform("collect", slot, attempt, wave) | Collected |

### Collected — fork

| Condition | Actions | To |
|---|---|---|
| status == 11 | status = perform("confirm", slot, attempt, wave) | Confirmed |
| status != 0 | | TransportFailure |
| else | status = perform("review", slot, attempt, wave) | Reviewed |

### Confirmed — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | | TransportFailure |
| else | status = perform("review", slot, attempt, wave) | Reviewed |

### Reviewed — fork

| Condition | Actions | To |
|---|---|---|
| status == 0 | cleanup = perform("retire", slot, attempt, wave) | Retired |
| status == 10 | cleanup = perform("retire", slot, attempt, wave) | Retired |
| else | | TransportFailure |

### Retired — fork

| Condition | Actions | To |
|---|---|---|
| status == 10 && attempt >= 3 | result_code = 1 | ReviewExhausted |
| status == 10 | attempt = attempt + 1<br>status = perform("revise", slot, attempt, wave) | Returned |
| status != 0 | | TransportFailure |
| slot < total | slot = slot + 1<br>attempt = 1<br>status = perform("collect", slot, attempt, wave) | Collected |
| else | status = perform("merge", 0, 0, wave) | Merged |

### Returned — fork

| Condition | Actions | To |
|---|---|---|
| status != 0 | | TransportFailure |
| else | status = perform("collect", slot, attempt, wave) | Collected |

### Merged — fork

| Condition | Actions | To |
|---|---|---|
| status == 10 | | ReturnBatch |
| status != 0 | | TransportFailure |
| else | status = perform("accept", 0, 0, wave) | Verified |

### Verified — fork

| Condition | Actions | To |
|---|---|---|
| status == 10 | | ReturnBatch |
| status != 0 | | TransportFailure |
| else | result_code = 0 | ReadyForIntegrator |

### ReturnBatch — fork

| Condition | Actions | To |
|---|---|---|
| wave >= 2 | result_code = 1 | BatchExhausted |
| else | wave = wave + 1<br>slot = 1<br>attempt = 1 | Validate |

### InvalidPlan — end

### TransportFailure — end

### ReviewExhausted — end

### BatchExhausted — end

### ReadyForIntegrator — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| InvalidPlan | true | Response("InvalidPlan") |
| TransportFailure | true | Response("TransportFailure") |
| ReviewExhausted | true | Response("ReviewExhausted") |
| BatchExhausted | true | Response("BatchExhausted") |
| ReadyForIntegrator | true | Response("ReadyForIntegrator") |
