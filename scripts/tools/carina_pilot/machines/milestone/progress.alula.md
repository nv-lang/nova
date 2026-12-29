# Machine: CarinaMilestone

- machine: CarinaMilestone
- revision: 1
- alula_version: 0.38
- language: en

## Input

| name | type | note |
|---|---|---|
| emitted | int | Current C outputs |
| inputs | int | Qualified external probes |
| examples | int | Windows Clang verified examples on this revision |
| packages | int | Windows Clang built repositories on this revision |

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| emitted | int | input.emitted | — |
| inputs | int | input.inputs | — |
| examples | int | input.examples | — |
| packages | int | input.packages | — |
| result_code | int | 2 | — |
| notice | str | "" | — |

## States

- Initial state: Count

### Count — fork

| Condition | Actions | To |
|---|---|---|
| emitted < 0 \|\| emitted > 118 \|\| inputs < 0 \|\| inputs > 18 \|\| examples < 0 \|\| examples > 118 \|\| packages < 0 \|\| packages > 9 | | Invalid |
| else | notice = "0.2.5 — C ${emitted}/118, входы пакетов ${inputs}/18. Для 0.3 подтверждено на Windows + Clang — примеры ${examples}/118, пакеты ${packages}/9."<br>result_code = 0 | Report |

### Report — end

### Invalid — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Report | true | Response("Report") |
| Invalid | true | Response("Invalid") |
