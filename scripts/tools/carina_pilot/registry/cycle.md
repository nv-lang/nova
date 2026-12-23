# Host registry

registry_version: 2
alula_version: 0.35
language: en

## Tools

```alula
input_text(key str) volatile -> str
task_count() volatile -> int
perform(stage str, slot int, attempt int, wave int) acting -> int
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| input_text | objects: immutable launch arguments | — |
| task_count | objects: immutable work list | — |
| perform | — | objects: isolated batch directory and worker threads |
