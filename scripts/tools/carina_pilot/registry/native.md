# Host registry

registry_version: 2
alula_version: 0.38
language: en

## Types

```alula
NativeRow { key str, emit str, loss str, stage str, status str, outcome str, code str }
```

## Tools

```alula
native_snapshot() volatile -> []NativeRow
previous_snapshot() volatile -> []NativeRow
input_text(key str) volatile -> str
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| native_snapshot | objects: current native audit | — |
| previous_snapshot | objects: accepted native audit | — |
| input_text | objects: pinned example key | — |
