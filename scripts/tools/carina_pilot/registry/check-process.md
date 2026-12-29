# Host registry


registry_version: 2
alula_version: 0.38
language: en

## Types

```alula
ProcessCall enum
  | RunIt { program str, argv []str, folder str, stdin str }
ProcessRequest { call ProcessCall }
ProcessResult enum
  | Completed { code int, stdout_hex str, stderr_hex str, stdout_total int, stderr_total int, stdout_truncated bool, stderr_truncated bool }
```

## Services

| id | input | result |
|---|---|---|
| process | ProcessRequest | ProcessResult |
