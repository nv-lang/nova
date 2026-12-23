# Host registry

registry_version: 2
alula_version: 0.35
language: en

## Tools

```alula
queue_keys(key str) volatile -> []str
input_text(key str) volatile -> str
probe_status(id str, base str, head str) acting -> int
measure(key str) volatile -> int
dispatch(job str) acting -> nothing
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| queue_keys | objects: reviewed queue snapshot | — |
| input_text | objects: immutable operator snapshot | — |
| probe_status | objects: local commit graph | objects: bounded child process |
| measure | objects: immutable operator snapshot | — |
| dispatch | — | objects: one configured job |
