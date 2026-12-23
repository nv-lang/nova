# Host registry

registry_version: 2
alula_version: 0.34
language: en

## Tools

```alula
task_count() volatile -> int
perform(stage str, slot int, attempt int, wave int) acting -> int
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| task_count | objects: immutable work list | — |
| perform | — | objects: isolated batch directory and worker threads |
