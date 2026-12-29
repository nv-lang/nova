# Machine: CarinaPackages

- machine: CarinaPackages
- revision: 2
- alula_version: 0.38
- language: en

## Types

```alula
PackageRow { key str, expect str, emit str, codes []str, obj str, link str, status str, behavior str }
```

## Tools

```alula
package_snapshot() volatile -> []PackageRow
previous_snapshot() volatile -> []PackageRow
```

## Functions

```
idle(r PackageRow) -> bool => r.obj == "-" && r.link == "-" && r.status == "-" && r.behavior == "-"
valid(r PackageRow) -> bool =>
    (r.expect == "run" || r.expect == "E_THREAD_AFFINE_REMOVED") &&
    !r.codes.any{|c| c == "E_NOVAC_ICE"} &&
    ((r.emit == "reject" && length(r.codes) > 0 && idle(r)) ||
     (r.emit == "c" && length(r.codes) == 0 &&
       (idle(r) || (r.obj == "fail" && r.link == "-" && r.status == "-" && r.behavior == "-") ||
        (r.obj == "ok" && (((r.link == "-" || r.link == "fail") && r.status == "-" && r.behavior == "-") ||
         (r.link == "ok" && ((r.status == "-" && r.behavior == "-") ||
          (r.status != "-" && r.status != "" && (r.behavior == "pass" || r.behavior == "fail")))))))))
matched(r PackageRow) -> bool => r.expect != "run" && r.codes.any{|c| c == r.expect}
clean(r PackageRow) -> bool => matched(r) && !r.codes.any{|c| c != r.expect}
passed(r PackageRow) -> bool => r.expect == "run" && r.status == "0" && r.behavior == "pass"
accepted(r PackageRow) -> bool => clean(r) || passed(r)
listed(keys []str, k str) -> bool => keys.any{|x| x == k}
first_key(keys []str) -> str => keys.fold("", |prev, k| if prev == "" { k } else { prev })
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| rows | []PackageRow | [] | — |
| prior | []PackageRow | [] | — |
| pending | []PackageRow | [] | — |
| compiler | []PackageRow | [] | — |
| progressing | []PackageRow | [] | — |
| generated | []str | [] | — |
| built | []str | [] | — |
| linked | []str | [] | — |
| ran | []str | [] | — |
| completed | []str | [] | — |
| found | []str | [] | — |
| lost | []str | [] | — |
| closest | int | -1 | — |
| emitted | int | 0 | — |
| objects | int | 0 | — |
| links | int | 0 | — |
| executions | int | 0 | — |
| correct | int | 0 | — |
| refusals | int | 0 | — |
| mixed | int | 0 | — |
| qualified | int | 0 | — |
| regressions | int | 0 | — |
| notice | str | "" | — |
| result_code | int | 2 | — |

## States

- Initial state: Read

### Read — operation

| Actions | To |
|---|---|
| rows = package_snapshot()<br>prior = previous_snapshot() | Check |

### Check — fork

| Condition | Actions | To |
|---|---|---|
| length(rows) != 18 \|\| length(prior) != 18 | | Invalid |
| rows.any{\|r\| !valid(r)} \|\| prior.any{\|r\| !valid(r)} | | Invalid |
| else | | Compare |

### Compare — operation

| Actions | To |
|---|---|
| generated = rows.filter{\|r\| r.emit == "c"}.map{\|r\| r.key}<br>built = rows.filter{\|r\| r.obj == "ok"}.map{\|r\| r.key}<br>linked = rows.filter{\|r\| r.link == "ok"}.map{\|r\| r.key}<br>ran = rows.filter{\|r\| r.status != "-"}.map{\|r\| r.key}<br>completed = rows.filter{\|r\| accepted(r)}.map{\|r\| r.key}<br>found = rows.filter{\|r\| matched(r)}.map{\|r\| r.key}<br>pending = rows.filter{\|r\| r.expect == "run" && !passed(r)} | Count |

### Count — operation

| Actions | To |
|---|---|
| emitted = length(generated)<br>objects = length(built)<br>links = length(linked)<br>executions = length(ran)<br>correct = length(rows.filter{\|r\| passed(r)})<br>refusals = length(rows.filter{\|r\| clean(r)})<br>mixed = length(found) - refusals<br>qualified = length(completed)<br>closest = pending.fold(-1, \|n, r\| if n < 0 \|\| length(r.codes) < n { length(r.codes) } else { n })<br>lost = prior.filter{\|r\| (r.status != "-" && !listed(ran, r.key)) \|\| (accepted(r) && !listed(completed, r.key)) \|\| (matched(r) && !listed(found, r.key)) \|\| (r.link == "ok" && !listed(linked, r.key)) \|\| (r.obj == "ok" && !listed(built, r.key)) \|\| (r.emit == "c" && !listed(generated, r.key))}.map{\|r\| r.key} | Candidates |

### Candidates — operation

| Actions | To |
|---|---|
| compiler = pending.filter{\|r\| listed(r.codes, "E_NOVAC_SUBSET")}<br>progressing = compiler.filter{\|r\| prior.any{\|old\| old.key == r.key && length(old.codes) > length(r.codes)}} | Decide |

### Decide — fork

| Condition | Actions | To |
|---|---|---|
| length(lost) > 0 | regressions = length(lost)<br>notice = first_key(lost) | Regression |
| rows.any{\|r\| r.expect != "run" && r.emit == "c"} | notice = first_key(rows.filter{\|r\| r.expect != "run" && r.emit == "c"}.map{\|r\| r.key}) | FalseAccept |
| qualified == 18 | result_code = 0 | PackageGatePassed |
| length(progressing) > 0 | notice = first_key(progressing.map{\|r\| r.key}) | Repair |
| length(compiler) > 0 | notice = first_key(compiler.map{\|r\| r.key}) | Repair |
| length(pending) > 0 | notice = first_key(pending.filter{\|r\| length(r.codes) == closest}.map{\|r\| r.key}) | Repair |
| else | notice = first_key(rows.filter{\|r\| !accepted(r)}.map{\|r\| r.key}) | Repair |

### Invalid — end

### Regression — end

### FalseAccept — end

### Repair — end

### PackageGatePassed — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Invalid | true | Response("Invalid") |
| Regression | true | Response("Regression") |
| FalseAccept | true | Response("FalseAccept") |
| Repair | true | Response("Repair") |
| PackageGatePassed | true | Response("PackageGatePassed") |
