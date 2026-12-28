# Host registry

registry_version: 2
alula_version: 0.36
language: en

## Types

```alula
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

## Services

| id | input | result |
|---|---|---|
| agent | AgentRequest | AgentResult |
| files | FilesRequest | FilesResult |
