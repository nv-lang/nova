# Machine: PilotHandoff

- machine: PilotHandoff
- revision: 1
- alula_version: 0.38
- language: en

## Types

```
ProcessCall enum
  | RunIt { program str, argv []str, folder str, stdin str }
ProcessRequest { call ProcessCall }
ProcessResult enum
  | Completed { code int, stdout_hex str, stderr_hex str, stdout_total int, stderr_total int, stdout_truncated bool, stderr_truncated bool }
```

## Input

| name | type | note |
|---|---|---|
| program | str | the program to run |
| argv | []str | arguments |
| folder | str | working directory |
| stdin | str | input |
| applied | str | Exact transport receipt in hex |
| rejected | str | Exact pre-dispatch refusal in hex |

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| code | int | -1 | — |
| output | str | "" | — |

## Parties

| name | id | kind | setting | parse | profile | signals | counter |
|---|---|---|---|---|---|---|---|
| process | process | service | — | — | — | — | attempts |

## States

- Initial state: Run

### Run — appeal
- Party: process
- Request:

| request_field | expression |
|---|---|
| call | ProcessCall.RunIt { program: input.program, argv: input.argv, folder: input.folder, stdin: input.stdin } |

| Event | Condition | Actions | To |
|---|---|---|---|
| response: Completed { code: c, stdout_hex: out, stderr_hex: err, stdout_total: n, stderr_total: m, stdout_truncated: a, stderr_truncated: b } | | code = c<br>output = if a { "" } else { out } | Receipt |
| failure(reason) | | | Unknown |

### Receipt — fork

| Condition | Actions | To |
|---|---|---|
| output == "" \|\| input.applied == input.rejected | | Unknown |
| code == 0 && output == input.applied | | Applied |
| code == 1 && output == input.rejected | | Rejected |
| else | | Unknown |

### Applied — end

### Rejected — end

### Unknown — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Applied | true | Response("Applied") |
| Rejected | true | Response("Rejected") |
| Unknown | true | Response("Unknown") |
