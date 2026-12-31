# Machine: NovaSpecRefresh

- machine: NovaSpecRefresh
- revision: 1
- alula_version: 0.38
- language: en

Manual Plan 296 audit. The driver reports measured results. Two separate
review records are required after the automated checks.

## Parties

| name | id | kind | setting | parse | profile | signals | counter |
|---|---|---|---|---|---|---|---|
| operator | operator | free_input | — | — | — | passed, failed, stop | — |

## States

- Initial state: Release

### Release — appeal
- Party: operator

| Event | Condition | Actions | To |
|---|---|---|---|
| signal(passed) | | | Text |
| signal(failed) | | | Repair |
| signal(stop) | | | Stopped |

### Text — appeal
- Party: operator

| Event | Condition | Actions | To |
|---|---|---|---|
| signal(passed) | | | Examples |
| signal(failed) | | | Repair |
| signal(stop) | | | Stopped |

### Examples — appeal
- Party: operator

| Event | Condition | Actions | To |
|---|---|---|---|
| signal(passed) | | | Guards |
| signal(failed) | | | Repair |
| signal(stop) | | | Stopped |

### Guards — appeal
- Party: operator

| Event | Condition | Actions | To |
|---|---|---|---|
| signal(passed) | | | NormReview |
| signal(failed) | | | Repair |
| signal(stop) | | | Stopped |

### NormReview — appeal
- Party: operator

| Event | Condition | Actions | To |
|---|---|---|---|
| signal(passed) | | | EvidenceReview |
| signal(failed) | | | Repair |
| signal(stop) | | | Stopped |

### EvidenceReview — appeal
- Party: operator

| Event | Condition | Actions | To |
|---|---|---|---|
| signal(passed) | | | Accepted |
| signal(failed) | | | Repair |
| signal(stop) | | | Stopped |

### Repair — end

### Stopped — end

### Accepted — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Repair | true | Response("Repair") |
| Stopped | true | Response("Stopped") |
| Accepted | true | Response("Accepted") |
