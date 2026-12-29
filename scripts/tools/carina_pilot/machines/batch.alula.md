# Machine: CarinaBatch

- machine: CarinaBatch
- revision: 2
- alula_version: 0.38
- language: en

## Types

```alula
Observation { baseline str, modern str, prior str, previous str, original str, current str, flag str, old_flag str, original_codes []str, current_codes []str }
```

## Tools

```
observations() volatile -> []Observation
measure(key str) volatile -> int
dispatch(job str) acting
```

## Functions

```
contains_code(codes []str, code str) -> bool => length(codes.filter{|c| c == code}) > 0
crashed(codes []str) -> bool => contains_code(codes, "E_NOVAC_ICE")
ice_seen(r Observation) -> bool => crashed(r.original_codes) || crashed(r.current_codes)
status_ok(s str) -> bool => s == "C" || s == "reject"
flag_ok(s str) -> bool => s == "0" || s == "1"
consistent(s str, codes []str) -> bool =>
    crashed(codes) || ((s == "D78") == contains_code(codes, "E_D78_MODULE_PATH_MISMATCH"))
valid(r Observation) -> bool =>
    flag_ok(r.flag) && flag_ok(r.old_flag) && status_ok(r.current) && status_ok(r.previous) &&
    (status_ok(r.original) || r.original == "D78") && (status_ok(r.prior) || r.prior == "D78") &&
    consistent(r.original, r.original_codes) && consistent(r.current, r.current_codes)
regressed(r Observation) -> bool =>
    r.flag == "1" ||
    ((r.prior == "C" || r.baseline == "C") && r.original != "C") ||
    ((r.previous == "C" || r.modern == "C" || r.original == "C") && r.current != "C") ||
    ((r.baseline == "D78") != (r.original == "D78"))
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
| result_code | int | 0 | — |
| rows | []Observation | [] | — |
| original | int | -1 | — |
| d78 | int | -1 | — |
| size | int | -1 | — |
| current | int | -1 | — |
| losses | int | -1 | — |
| ice | int | -1 | — |
| positive | int | -1 | — |
| negative | int | -1 | — |
| mutation | int | -1 | — |
| guards | int | -1 | — |
| linux | int | -1 | — |
| windows | int | -1 | — |
| native | int | -1 | — |
| packages | int | -1 | — |
| canon | int | -1 | — |
| review | int | -1 | — |

## States

- Initial state: Collect

### Collect — operation

| Actions | To |
|---|---|
| rows = observations()<br>size = length(rows)<br>original = length(rows.filter{\|r\| r.original == "C"})<br>d78 = length(rows.filter{\|r\| r.original == "D78"})<br>current = length(rows.filter{\|r\| r.current == "C"})<br>losses = length(rows.filter{\|r\| regressed(r)})<br>ice = length(rows.filter{\|r\| ice_seen(r)}) | Integrity |

### Integrity — fork

| Condition | Actions | To |
|---|---|---|
| length(rows.filter{\|r\| !valid(r)}) > 0 | result_code = 2 | InvalidEvidence |
| size != 118 | | RepairCorpus |
| ice > 0 | | ReproduceIce |
| losses > 0 | | BisectBatch |
| else | | CheckClass |

### CheckClass — operation

| Actions | To |
|---|---|
| positive = measure("positive")<br>negative = measure("negative")<br>mutation = measure("mutation")<br>review = measure("review") | ClassProof |

### ClassProof — fork

| Condition | Actions | To |
|---|---|---|
| positive != 1 | | VerifyPositive |
| negative != 1 | | VerifyNegative |
| mutation != 1 | | KillMutation |
| review != 1 | | ReviewClass |
| else | | Candidate |

### Candidate — operation

| Actions | To |
|---|---|
| guards = measure("guards")<br>linux = measure("linux")<br>windows = measure("windows")<br>native = measure("native")<br>packages = measure("packages")<br>canon = measure("canon") | Acceptance |

### Acceptance — fork

| Condition | Actions | To |
|---|---|---|
| guards != 1 | | CheckGuards |
| linux != 1 | | BootstrapLinux |
| current < 100 | | ExpandCoverage |
| native > 18 \|\| packages > 18 \|\| canon > 100 | | RepairCorpus |
| native < 1 | | RunFirstPackage |
| windows != 1 | | BootstrapWindows |
| current < 118 | | RemainingExamples |
| packages != 18 | | VerifyPackages |
| canon != 100 | | AuditCanon |
| else | | OwnerReview |

### RepairCorpus — end
- On entry: dispatch("RepairCorpus")

### ReproduceIce — end
- On entry: dispatch("ReproduceIce")

### BisectBatch — end
- On entry: dispatch("BisectBatch")


### VerifyPositive — end
- On entry: dispatch("VerifyPositive")

### VerifyNegative — end
- On entry: dispatch("VerifyNegative")

### KillMutation — end
- On entry: dispatch("KillMutation")

### ReviewClass — end
- On entry: dispatch("ReviewClass")

### CheckGuards — end
- On entry: dispatch("CheckGuards")

### BootstrapLinux — end
- On entry: dispatch("BootstrapLinux")

### ExpandCoverage — end
- On entry: dispatch("ExpandCoverage")

### RunFirstPackage — end
- On entry: dispatch("RunFirstPackage")

### BootstrapWindows — end
- On entry: dispatch("BootstrapWindows")

### RemainingExamples — end
- On entry: dispatch("RemainingExamples")

### VerifyPackages — end
- On entry: dispatch("VerifyPackages")

### AuditCanon — end
- On entry: dispatch("AuditCanon")

### OwnerReview — end

### InvalidEvidence — end

## Output

- Result: str

| end | when | response |
|---|---|---|
| RepairCorpus | true | Response("RepairCorpus") |
| ReproduceIce | true | Response("ReproduceIce") |
| BisectBatch | true | Response("BisectBatch") |
| VerifyPositive | true | Response("VerifyPositive") |
| VerifyNegative | true | Response("VerifyNegative") |
| KillMutation | true | Response("KillMutation") |
| ReviewClass | true | Response("ReviewClass") |
| CheckGuards | true | Response("CheckGuards") |
| BootstrapLinux | true | Response("BootstrapLinux") |
| ExpandCoverage | true | Response("ExpandCoverage") |
| RunFirstPackage | true | Response("RunFirstPackage") |
| BootstrapWindows | true | Response("BootstrapWindows") |
| RemainingExamples | true | Response("RemainingExamples") |
| VerifyPackages | true | Response("VerifyPackages") |
| AuditCanon | true | Response("AuditCanon") |
| InvalidEvidence | true | Response("InvalidEvidence") |
| OwnerReview | true | Response("OwnerReview") |
