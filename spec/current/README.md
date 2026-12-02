# Consolidated language specification

| Chapter | Russian | English |
| --- | --- | --- |
| Concurrency (pilot) | [Конкурентность](concurrency.ru.md) | [Concurrency](concurrency.en.md) |

The two editions carry equal authority. See the [decision journal](../decisions/README.md)
and the [feature index](../decisions/INDEX-by-feature.md) for source decisions.
The pilot covers the tagged decisions and the rules cited in both editions.
The [pilot report](../decisions/README.md#consolidation-pilot)
records questions for the owner.

## Update a chapter

Under the existing D-block heading, add its stable anchor and metadata.

```markdown
<a name="current-d75"></a>
<!-- feature: concurrency; revised-by: D408 D442 D455; revises: - -->
```

Keep existing headings and anchors. Set `revised-by:` to the successor
decisions and `revises:` to the predecessors. Use `-` for an empty list.
Update both ends of a revision link. If the entire decision is superseded,
append `; status: superseded` inside the comment. In both chapters cite
`[Dn](../decisions/<file>.md#current-dn)`. When a superseded decision is
needed to explain the rule, cite the successor on the same line with `→`.

Change the D-block, both chapters and the feature index in one commit.
After reviewing both editions against their sources, record the review.
Run these commands from the repository root.

```sh
python3 scripts/guards/check-spec-current.py --write-index
python3 scripts/guards/check-spec-current.py --record-review concurrency
python3 scripts/guards/check-spec-current.py --base origin/main
```

The check compares languages per commit in `BASE..HEAD` and also checks
pending edits. It validates links, citations, revision metadata and the
generated index. Reviewers verify that each cited source supports its rule
and that both editions have the same meaning.

The freshness check compares the current D-blocks against the reviewed
source hashes. With drift, it reads the first-parent snapshot from 14 days
ago. The check fails if a source already diverged at that snapshot and its
recorded review has stayed the same. A recent review or a newer divergence
has a 14-day grace period. A change to a neighboring D-block does not
change the reviewed hash. Use full Git history for this check.
