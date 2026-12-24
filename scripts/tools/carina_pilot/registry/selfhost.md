# Host registry

registry_version: 2
alula_version: 0.35
language: en

## Tools

```alula
input_text(key str) volatile -> str
measure(key str) volatile -> int
build_step(id str) acting -> int
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| input_text | objects: immutable operator snapshot | — |
| measure | objects: immutable operator snapshot | — |
| build_step | objects: approved source and build manifest | objects: private build directory |
