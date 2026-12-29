# Machine: CarinaQualification

- machine: CarinaQualification
- revision: 1
- alula_version: 0.38
- language: en

## Types

```alula
NativeRow { key str, emit str, loss str, stage str, status str, outcome str, code str }
```

## Tools

```alula
native_snapshot() volatile -> []NativeRow
previous_snapshot() volatile -> []NativeRow
input_text(key str) volatile -> str
```

## Functions

```
ran(r NativeRow) -> bool => r.outcome == "ExitedZero" || r.outcome == "ExpectedPanic"
object_built(r NativeRow) -> bool => r.emit == "C" && r.stage != "compile_error"
valid_stage(r NativeRow) -> bool =>
    (r.emit == "reject" && r.stage == "" && r.outcome == "" && r.status == "" && r.code == "") ||
    (r.emit == "C" && (
        (r.stage == "compile_error" && r.status == "-" && r.outcome == "CompileFailure" && r.code == "2") ||
        (r.stage == "link_error" && r.status == "-" && (
            (r.outcome == "NeedsDriver" && r.code == "0") || (r.outcome == "LinkFailure" && r.code == "2"))) ||
        (r.stage == "linked" && (
            (r.outcome == "ExitedZero" && r.status == "0" && r.code == "0") ||
            (r.outcome == "ExpectedPanic" && r.status == "101" && r.code == "0") ||
            (r.outcome == "RunFailure" && r.status != "-" && r.code == "2")))))
listed(keys []str, k str) -> bool => keys.any{|item| item == k}
first_key(keys []str) -> str => keys.fold("", |prior, k| if prior == "" { k } else { prior })
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| rows | []NativeRow | [] | — |
| prior | []NativeRow | [] | — |
| focus | str | "" | — |
| generated | []str | [] | — |
| built | []str | [] | — |
| executed | []str | [] | — |
| normal | []str | [] | — |
| expected_panics | []str | [] | — |
| failed | []str | [] | — |
| lost | []str | [] | — |
| emitted | int | 0 | — |
| objects | int | 0 | — |
| linked | int | 0 | — |
| passed | int | 0 | — |
| drivers | int | 0 | — |
| panics | int | 0 | — |
| notice | str | "" | — |
| result_code | int | 2 | — |

## States

- Initial state: Snapshot

### Snapshot — operation

| Actions | To |
|---|---|
| rows = native_snapshot()<br>prior = previous_snapshot()<br>focus = input_text("focus") | Check |

### Check — fork

| Condition | Actions | To |
|---|---|---|
| length(rows) != 118 \|\| length(prior) != 118 | | Invalid |
| rows.any{\|r\| !valid_stage(r) \|\| (r.loss != "0" && r.loss != "1")} | | Invalid |
| prior.any{\|r\| !valid_stage(r) \|\| r.loss != "0"} | | Invalid |
| focus != "-" && !rows.any{\|r\| r.key == focus} | | Invalid |
| else | | Compare |

### Compare — operation

| Actions | To |
|---|---|
| generated = rows.filter{\|r\| r.emit == "C"}.map{\|r\| r.key}<br>built = rows.filter{\|r\| object_built(r)}.map{\|r\| r.key}<br>executed = rows.filter{\|r\| ran(r)}.map{\|r\| r.key}<br>normal = rows.filter{\|r\| r.outcome == "ExitedZero"}.map{\|r\| r.key}<br>expected_panics = rows.filter{\|r\| r.outcome == "ExpectedPanic"}.map{\|r\| r.key}<br>failed = rows.filter{\|r\| r.code == "2"}.map{\|r\| r.key}<br>emitted = length(generated)<br>objects = length(built)<br>linked = length(rows.filter{\|r\| r.stage == "linked"})<br>passed = length(executed)<br>drivers = length(rows.filter{\|r\| r.outcome == "NeedsDriver"})<br>panics = length(rows.filter{\|r\| r.outcome == "ExpectedPanic"})<br>lost = prior.filter{\|r\| (r.outcome == "ExitedZero" && !listed(normal, r.key)) \|\| (r.outcome == "ExpectedPanic" && !listed(expected_panics, r.key)) \|\| (object_built(r) && !listed(built, r.key)) \|\| (r.emit == "C" && !listed(generated, r.key))}.map{\|r\| r.key} | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| length(lost) > 0 | notice = first_key(lost) | Regression |
| rows.any{\|r\| r.loss == "1"} | notice = first_key(rows.filter{\|r\| r.loss == "1"}.map{\|r\| r.key}) | Regression |
| focus != "-" && !listed(executed, focus) | notice = focus | Hold |
| length(failed) > 0 | notice = first_key(failed) | Repair |
| emitted < 100 | | Expand |
| else | result_code = 0 | NativeGatePassed |

### Invalid — end

### Regression — end

### Hold — end

### Repair — end

### Expand — end

### NativeGatePassed — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Invalid | true | Response("Invalid") |
| Regression | true | Response("Regression") |
| Hold | true | Response("Hold") |
| Repair | true | Response("Repair") |
| Expand | true | Response("Expand") |
| NativeGatePassed | true | Response("NativeGatePassed") |
