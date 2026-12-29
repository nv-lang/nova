# Machine: PilotAgent

- machine: PilotAgent
- revision: 2
- alula_version: 0.38
- language: en

## Types

```
AgentCall enum
  | Ask { instruction str, input str }
AgentRequest { call AgentCall }
AgentResult enum
  | Answered { answer str }
FilesCall enum
  | ReadIt { name str, offset int, limit int }
  | WriteIt { name str, text str }
  | MoveIt { name str, target str }
  | DeleteIt { name str }
  | ExistsIt { name str }
  | ListIt { names []str }
FilesRequest { call FilesCall }
FilesResult enum
  | Read { hex str, identity str }
  | Changed { operation str }
  | Exists { present bool }
  | Listed { names []str }
```

## Input

| name | type | note |
|---|---|---|
| instruction | str | Frozen BB operation |
| digest | str | Frozen BB command and prompt |
| manifest | str | Exact frozen manifest bytes in hex |

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| output | str | "" | — |

## Parties

| name | id | kind | setting | parse | profile | signals | counter |
|---|---|---|---|---|---|---|---|
| agent | agent | service | — | — | — | — | attempts |
| files | files | service | — | — | — | — | file_attempts |

## States

- Initial state: Inspect
### Inspect — appeal
- Party: files
- Request:

| request_field | expression |
|---|---|
| call | FilesCall.ReadIt { name: "manifest", offset: 0, limit: 65536 } |

| Event | Condition | Actions | To |
|---|---|---|---|
| response: Read { hex: out, identity: ident } | | output = out | Admission |
| response: Changed { operation: op } | | output = "unexpected change" | Failed |
| response: Exists { present: exists } | | output = "unexpected existence result" | Failed |
| response: Listed { names: items } | | output = "unexpected listing" | Failed |
| failure(reason) | | output = text(reason) | Failed |

### Admission — fork

| Condition | Actions | To |
|---|---|---|
| output == input.manifest && output != "" && (input.instruction == "PilotSpawn" \|\| input.instruction == "PilotTell") | | Run |
| else | output = "manifest mismatch" | Failed |


### Run — appeal
- Party: agent
- Request:

| request_field | expression |
|---|---|
| call | AgentCall.Ask { instruction: input.instruction, input: input.digest } |

| Event | Condition | Actions | To |
|---|---|---|---|
| response: Answered { answer: reply } | | output = reply | Done |
| failure(reason) |  | output = text(reason) | Failed |

### Done — end

### Failed — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| Done | true | Response(output) |
| Failed | true | Refusal(FailCode.NoResult, output) |
