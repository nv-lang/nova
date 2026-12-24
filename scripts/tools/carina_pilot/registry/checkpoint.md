# Host registry

registry_version: 2
alula_version: 0.35
language: en

## Tools

```alula
input_text(key str) volatile -> str
git_step(id str) acting -> int
```

## Tool metadata

| name | reads | writes |
|---|---|---|
| input_text | objects: verified delta digest | — |
| git_step | objects: approved paths and Git refs | objects: local commit and origin branch |
