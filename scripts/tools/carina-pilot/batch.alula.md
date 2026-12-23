# Machine: CarinaBatch

- machine: CarinaBatch
- revision: 1
- alula_version: 0.35
- language: en

## Types

```alula
type Observation { baseline str, modern str, prior str, previous str, original str, current str, flag str, ice int }
```

## Tools

```
observations() volatile -> []Observation
measure(key str) volatile -> int
dispatch(job str) acting
```

## Functions

```
fn regressed(r Observation) -> bool =>
    r.flag == "1" ||
    ((r.prior == "C" || r.baseline == "C") && r.original != "C") ||
    ((r.previous == "C" || r.modern == "C" || r.original == "C") && r.current != "C") ||
    ((r.baseline == "D78") != (r.original == "D78"))
```

## Data

| name | type | initial | non_decreasing |
|---|---|---|---|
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
| rows = observations()<br>size = length(rows)<br>original = length(rows.filter(\|r\| r.original == "C"))<br>d78 = length(rows.filter(\|r\| r.original == "D78"))<br>current = length(rows.filter(\|r\| r.current == "C"))<br>losses = length(rows.filter(\|r\| regressed(r)))<br>ice = length(rows.filter(\|r\| r.ice > 0)) | Integrity |

### Integrity — fork

| Condition | Actions | To |
|---|---|---|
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
| OwnerReview | true | Response("OwnerReview") |
