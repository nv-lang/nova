# Machine: PilotWait

- machine: PilotWait
- revision: 1
- alula_version: 0.38
- language: en

## Types

```alula
Delay { interval_ms int }
```

## Input

| name | type | note |
|---|---|---|
| interval_ms | int | Poll interval in milliseconds |

## Parties

| name | id | kind | setting | parse | profile | signals | counter |
|---|---|---|---|---|---|---|---|
| timer | timer | service | — | — | — | — | attempts |

## States

- Initial state: Wait

### Wait — appeal
- Party: timer
- Request:

| request_field | expression |
|---|---|
| interval_ms | input.interval_ms |

| Event | Condition | Actions | To |
|---|---|---|---|
| response(value) | | | Done |
| failure(reason) | | | Failed |

### Done — end

### Failed — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Done | true | Response("Ready") |
| Failed | true | Refusal(FailCode.NoResult, "Timer failed") |
