# Host registry

registry_version: 2
alula_version: 0.38
language: en

## Tools

```alula
input_text(key str) volatile -> str
task_count() volatile -> int
cursor(key str) volatile -> int
perform(stage str, slot int, attempt int, wave int, model str, effort str) acting -> int
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| input_text | objects: immutable launch arguments | — |
| cursor | objects: in-process cycle continuation | — |
| task_count | objects: immutable work list | — |
| perform | — | objects: isolated batch directory and worker threads |
