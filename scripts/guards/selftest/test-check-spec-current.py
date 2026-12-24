#!/usr/bin/env python3
"""Exercise the specification checks with a dated local Git history."""

import importlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

GUARD = Path(__file__).resolve().parents[1] / "check-spec-current.py"
sys.path.insert(0, str(GUARD.parent))
guard = importlib.import_module("check-spec-current")


class SpecCurrentTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.source = "spec/decisions/06-concurrency.md"
        self.chapters = ["spec/concurrency.ru.md", "spec/concurrency.md"]
        self.extra_paths = []
        self.run_git("init", "-q")
        self.rule = """## D1. First
<a name="current-d1"></a>
<!-- feature: concurrency; revised-by: D2; revises: -; status: superseded -->
Old rule.

## D2. Second
<a name="current-d2"></a>
<!-- feature: concurrency; revised-by: -; revises: D1 -->
Revised rule.

## D3. Neighbor
A separate rule.
"""
        self.citation = "[D1](decisions/06-concurrency.md#current-d1) → [D2](decisions/06-concurrency.md#current-d2)"
        self.write(self.source, self.rule)
        for chapter in self.chapters:
            self.write(chapter, self.citation + "\n")
        for language, page in guard.CONTENTS.items():
            chapter = guard.chapter_path("concurrency", language)
            self.write(page, f"[Concurrency]({chapter.name})\n")
        self.check("--write-index")
        self.check("--record-review", "concurrency")
        self.commit("2020-01-01")
        self.base = self.run_git("rev-parse", "HEAD").strip()

    def write(self, name, content):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")

    def run_git(self, *args, env=None):
        return subprocess.check_output(["git", "-C", str(self.root), *args], env=env, text=True)

    def commit(self, day):
        paths = [self.source, *self.chapters, *self.extra_paths, *map(str, guard.CONTENTS.values()), str(guard.INDEX), str(guard.REVIEWS)]
        paths = [Path(name).as_posix() for name in paths]
        self.run_git("add", "--", *paths)
        env = dict(os.environ, GIT_AUTHOR_DATE=f"{day}T12:00:00+00:00",
                   GIT_COMMITTER_DATE=f"{day}T12:00:00+00:00",
                   GIT_AUTHOR_NAME="Selftest", GIT_COMMITTER_NAME="Selftest",
                   GIT_AUTHOR_EMAIL="selftest@example.invalid", GIT_COMMITTER_EMAIL="selftest@example.invalid")
        staged = self.run_git("diff", "--cached", "--name-only").splitlines()
        scopes = [name for name in paths if name in staged]
        self.run_git("-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null",
                     "commit", "-s", "-qm", "Fixture revision", "--only", "--", *scopes, env=env)

    def check(self, *args, error=None):
        result = subprocess.run([sys.executable, str(GUARD), "--root", str(self.root), *args],
                                capture_output=True, text=True)
        if error is None:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertEqual(result.returncode, 1, result.stdout)
            self.assertIn(error, result.stderr)

    def test_syntax_group_checks_each_citing_pair(self):
        self.write(self.source, self.rule.replace("feature: concurrency", "feature: syntax"))
        for lang, contents in guard.CONTENTS.items():
            links = []
            for name in sorted(guard.SYNTAX_PAGES):
                path = guard.chapter_path(name, lang)
                self.extra_paths.append(str(path))
                self.write(path, self.citation if name == "types" else "# Title")
                links.append(f"[{name}]({path.name})")
            self.write(contents, "\n".join(links))
        self.write(guard.REVIEWS, "{}")
        self.check("--write-index")
        for name in sorted(guard.SYNTAX_PAGES):
            self.check("--record-review", name)
        self.check()
        self.commit("2020-01-02")
        base = self.run_git("rev-parse", "HEAD").strip()
        self.write("spec/types.ru.md", "# Missing sources")
        self.check(error="source citations differ")
        self.write("spec/types.md", "# Missing sources")
        self.check(error="missing sources")
        for lang in guard.CONTENTS:
            self.write(guard.chapter_path("types", lang), self.citation + "\nUpdated.")
        self.write(self.source, self.rule.replace("feature: concurrency", "feature: syntax")
                   .replace("Revised rule.", "Updated rule."))
        self.check("--record-review", "types")
        self.commit("2020-01-03")
        self.check("--base", base)

    def test_same_file_amendment_affects_review_hash(self):
        before = (self.root / guard.REVIEWS).read_text(encoding="utf-8")
        self.write(self.source, self.rule + "\n### D2 amendment\nAn additional rule.\n")
        self.check("--record-review", "concurrency")
        after = (self.root / guard.REVIEWS).read_text(encoding="utf-8")
        self.assertNotEqual(before, after)
        self.check()

    def test_named_amendment_heading_affects_review_hash(self):
        before = (self.root / guard.REVIEWS).read_text(encoding="utf-8")
        self.write(self.source, self.rule + "\n## D2 V2 amend\nAn additional rule.\n")
        self.check("--record-review", "concurrency")
        after = (self.root / guard.REVIEWS).read_text(encoding="utf-8")
        self.assertNotEqual(before, after)
        self.check()

    def test_second_primary_heading_is_rejected(self):
        self.write(self.source, self.rule + "\n## D2. Another primary rule\n")
        self.check(error="a tagged decision must have a unique heading")

    def test_language_pair_per_commit(self):
        self.write(self.chapters[0], self.citation + "\nRU change\n")
        self.check(error="working tree: change both languages")
        self.commit("2020-01-02")
        self.write(self.chapters[1], self.citation + "\nEN change\n")
        self.commit("2020-01-03")
        self.check("--base", self.base, error="change both languages")
        pair_base = self.run_git("rev-parse", "HEAD").strip()
        for chapter in self.chapters:
            self.write(chapter, self.citation + "\nPaired change\n")
        self.commit("2020-01-04")
        self.check("--base", pair_base)

    def test_provenance(self):
        chapter = self.chapters[0]
        self.write(chapter, self.citation.replace("#current-d2", "#missing"))
        self.check(error="invalid decision link")
        self.write(chapter, self.citation.replace(" → ", ", "))
        self.check(error="record the successor of superseded D1")
        self.write(chapter, self.citation + " [D9](decisions/06-concurrency.md#current-d9)")
        self.check(error="invalid decision link")
        self.write(chapter, "```markdown\n" + self.citation + "\n```\n")
        self.check(error="missing sources")
        self.write(chapter, self.citation + "\n")
        self.check()

    def test_feature_index(self):
        self.write(guard.INDEX, "Stale\n")
        self.check(error="feature index is stale")
        self.check("--write-index")
        self.check()
        self.write(self.source, self.rule.replace("revises: D1", "revises: -"))
        self.check("--write-index", error="missing reciprocal revision metadata")
        self.write(self.source, self.rule)
        self.check()

    def test_cyclic_revisions(self):
        cyclic = self.rule.replace("revised-by: D2; revises: -", "revised-by: D2; revises: D2")
        cyclic = cyclic.replace("revised-by: -; revises: D1", "revised-by: D1; revises: D1")
        self.write(self.source, cyclic)
        self.check("--write-index", error="cyclic decision revisions")
        self.write(self.source, self.rule)
        self.check()

    def test_contents(self):
        page = guard.CONTENTS["ru"]
        self.write(page, "[Concurrency](concurrency.md)\n")
        self.check(error="missing link to concurrency.ru.md")
        self.write(page, "[Concurrency](concurrency.ru.md)\n")
        self.check()

    def test_contents_requires_visible_link(self):
        page = guard.CONTENTS["ru"]
        link = "[Concurrency](concurrency.ru.md)"
        for hidden in (f"<!-- {link} -->", f"```markdown\n{link}\n```"):
            with self.subTest(hidden=hidden):
                self.write(page, hidden + "\n")
                self.check(error="missing link to concurrency.ru.md")

    def test_example_must_belong_to_the_construct_it_illustrates(self):
        marker = "<!-- nova-example: ../spec_tests/conformance/standalone/template.nv -->"
        for level in ("##", "###"):
            with self.assertRaisesRegex(ValueError, "missing example under Templates"):
                guard.syntax_example_groups(f"{level} Templates\n\n## Bytes\n{marker}\n")
        text = f"## Templates\n{marker}\n```nova\n## Inside code\n```\n## Topics moved to other chapters\n"
        self.assertEqual(guard.syntax_example_groups(text), [[marker.split()[2]]])

    def test_tracked_example_requires_fixture(self):
        for chapter in self.chapters:
            self.write(chapter, self.citation + "\n\n```nova\nfn main() => println(42)\n```\n")
        self.check(error="every Nova code block must reference a fixture")

    def test_example_fixtures_match_between_languages(self):
        code = "module standalone.example\nfn main() => println(42)\n"
        for index, chapter in enumerate(self.chapters):
            target = f"spec_tests/conformance/standalone/example_{index}.nv"
            self.write(target, "// EXPECT_STDOUT 42\n" + code)
            markup = f"<!-- nova-example: ../{target} -->\n\n```nova\n{code}```\n"
            self.write(chapter, self.citation + "\n\n" + markup + "\n```text\n42\n```\n")
        self.check(error="example fixtures differ between languages")

    def test_example_must_match_fixture(self):
        target = "../spec_tests/conformance/standalone/example.nv"
        fixture = "spec_tests/conformance/standalone/example.nv"
        source = "module standalone.example\nfn main() => println(42)\n"
        markup = f"<!-- nova-example: {target} -->\n\n```nova\n{source}```\n"
        self.write(fixture, source)
        for chapter in self.chapters:
            self.write(chapter, self.citation + "\n\n" + markup)
        self.check(error="declare EXPECT_STDOUT")
        self.write(fixture, "// EXPECT_STDOUT 42\n\n" + source)
        for suffix in ("", "\n```text\n43\n```\n", "\nExplanation.\n\nLater.\n\n```text\n42\n```\n"):
            for chapter in self.chapters:
                self.write(chapter, self.citation + "\n\n" + markup + suffix)
            self.check(error="show exact output immediately")
        markup += "\nOutput follows.\n\n```text\n42\n```\n"
        for chapter in self.chapters:
            self.write(chapter, self.citation + "\n\n" + markup)
        self.check()
        self.write(self.chapters[0], self.citation + "\n\n" + markup.replace("println(42)", "println(43)"))
        self.check(error="example differs from")
        self.write(self.chapters[0], self.citation + "\n\n" + markup)
        self.check()

    def test_norm_and_snapshot_without_pages(self):
        self.write(self.source, self.rule.replace("Revised rule.", "Updated rule."))
        self.check("--record-review", "concurrency")
        self.commit("2020-01-02")
        self.check("--base", self.base, error="D2: update both concurrency pages in the same commit")

    def test_norm_with_pages_but_without_snapshot(self):
        self.write(self.source, self.rule.replace("Revised rule.", "Updated rule."))
        for chapter in self.chapters:
            self.write(chapter, self.citation + "\nUpdated wording.\n")
        self.commit("2020-01-02")
        self.check("--base", self.base, error="D2: update the concurrency review snapshot in the same commit")

    def test_norm_and_both_pages_in_one_commit(self):
        self.write(self.source, self.rule.replace("A separate rule.", "Updated unrelated rule."))
        self.commit("2020-01-02")
        self.check("--base", self.base)
        self.write(self.source, self.rule.replace("Revised rule.", "Updated rule."))
        for chapter in self.chapters:
            self.write(chapter, self.citation + "\nUpdated wording.\n")
        self.check("--record-review", "concurrency")
        self.commit("2020-01-03")
        self.check("--base", self.base)

    def test_untagged_replacement(self):
        self.write(self.source, self.rule + "\n## D4. Replacement\n\n### Supersedes\n\nD2.\n")
        self.commit("2020-01-02")
        self.check("--base", self.base, error="tag D4; it revises D2")

    def test_revision_requires_index_in_same_commit(self):
        new = self.rule.replace("revised-by: -; revises: D1", "revised-by: D3; revises: D1")
        new = new.replace("## D3. Neighbor\n", '## D3. Neighbor\n<a name="current-d3"></a>\n'
                          '<!-- feature: concurrency; revised-by: -; revises: D2 -->\n')
        self.write(self.source, new)
        for chapter in self.chapters:
            self.write(chapter, self.citation + "\n[D3](decisions/06-concurrency.md#current-d3)\n")
        self.check("--record-review", "concurrency")
        self.commit("2020-01-02")
        self.check("--write-index")
        self.commit("2020-01-03")
        self.check("--base", self.base, error="update the feature index with the revision metadata")

    def test_shared_source_requires_both_features(self):
        new = self.rule.replace("## D3. Neighbor\n", '## D3. Neighbor\n<a name="current-d3"></a>\n'
                                '<!-- feature: effects; revised-by: -; revises: - -->\n')
        self.write(self.source, new)
        for language, index in guard.CONTENTS.items():
            chapter = guard.chapter_path("effects", language)
            self.extra_paths.append(str(chapter))
            self.write(chapter, self.citation + "\n[D3](decisions/06-concurrency.md#current-d3)\n")
            current = (self.root / index).read_text(encoding="utf-8")
            self.write(index, current + f"[Effects]({chapter.name})\n")
        self.check("--write-index")
        self.check("--record-review", "effects")
        self.commit("2020-01-02")
        both_features = self.run_git("rev-parse", "HEAD").strip()
        self.write(self.source, new.replace("Revised rule.", "Updated rule."))
        for chapter in self.chapters:
            self.write(chapter, self.citation + "\nUpdated wording.\n")
        self.check("--record-review", "concurrency")
        self.commit("2020-01-03")
        self.check("--base", both_features, error="D2: update both effects pages in the same commit")

    def test_freshness(self):
        self.write(self.source, self.rule.replace("A separate rule.", "An old unrelated edit."))
        self.commit("2020-01-02")
        self.check()
        self.write(self.source, self.rule.replace("Revised rule.", "Changed rule."))
        self.commit("2020-01-03")
        decisions = guard.sources(self.root)
        chapter_sources = guard.check_provenance(self.root, decisions)

        def at(day):
            instant = guard.datetime.fromisoformat(day + "T13:00:00+00:00")
            guard.check_freshness(self.root, decisions, chapter_sources, instant)

        at("2020-01-16")
        with self.assertRaisesRegex(ValueError, "exceed 14 days: D2"):
            at("2020-01-17")
        self.check(error="exceed 14 days: D2")
        self.check("--record-review", "concurrency")
        self.commit("2020-01-17")
        at("2020-01-17")
        self.write(self.source, self.rule.replace("Revised rule.", "Changed again."))
        self.commit("2020-01-18")
        at("2020-01-28")


if __name__ == "__main__":
    unittest.main()
