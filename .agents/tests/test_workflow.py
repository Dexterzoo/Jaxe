"""Offline checks for Jaxe PR drafts and selection of regression suites."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SKILLS = Path(__file__).resolve().parents[1] / "skills"
PLAN = SKILLS / "jaxe-regression/scripts/plan.py"
CHECK = SKILLS / "jaxe-pr/scripts/check.py"
DRAFT = """## Problem
Switching profiles loses the frame cap.
## Change
Restore the saved choice after a profile change.
## Verification
A saved cap of 30 reset to 60 before the fix and now stays at 30.
## Risks and rollback
Revert the settings change if a fresh profile no longer uses its defaults.
"""


class WorkflowTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)

    def invoke(self, script, *args, expected=0):
        proc = subprocess.run(
            [sys.executable, "-B", str(script), *args],
            cwd=self.work,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, expected, proc.stdout + proc.stderr)
        return proc.stdout

    def draft(
        self,
        body=DRAFT,
        branch="fix/restore-frame-cap",
        title="fix(launcher): restore the saved frame cap",
        expected=0,
        extra=(),
    ):
        (self.work / "draft.md").write_text(body, encoding="utf-8")
        return self.invoke(
            CHECK, "--branch", branch, "--title", title, "--body", "draft.md", *extra, expected=expected
        )

    def test_titles_branches_and_sections(self):
        self.draft()
        self.draft(branch="Fix/works_now", expected=1)
        self.draft(title="WIP changes", expected=1)
        self.draft(
            body=DRAFT.replace("## Problem", "## Change").replace(
                "## Change\nRestore", "## Problem\nRestore"
            ),
            expected=1,
        )
        self.draft(body=DRAFT.replace("## Verification", "## Test plan"), expected=1)
        self.draft(
            body=DRAFT.replace("Switching profiles loses the frame cap.", "<!-- details -->"), expected=1
        )

    def test_scoped_titles_accept_an_action_and_reject_missing_or_invalid_parts(self):
        self.draft(title="fix(launcher): keep Ultra reflections after restarting the launcher")
        self.draft(title="feat(frame-gen): add an F9 counter", branch="feat/f9-counter")
        for title in (
            "Keep Ultra reflections after restarting the launcher",
            "fix: restore the frame cap",
            "fix(): restore the frame cap",
            "unknown(gpu): restore the frame cap",
            "fix(Bad scope): restore the frame cap",
            "fix(gpu):restore the frame cap",
            "fix(gpu): WIP changes",
            "fix(gpu): todo later",
            "fix(gpu): #123",
            "fix(gpu): restore",
            "fix(gpu): restore the frame cap.",
            "fix(gpu): restore the\nframe cap",
        ):
            with self.subTest(title=title):
                self.draft(title=title, expected=1)

    def test_performance_required_by_kind_or_flag(self):
        self.draft(branch="perf/save-memory", expected=1)
        title = "perf(gpu): reuse the upload buffer"
        self.draft(title=title, expected=1)
        self.draft(extra=("--performance",), expected=1)
        draft = DRAFT.replace("## Risks", "## Performance\nGPU unavailable. Timing unverified.\n## Risks")
        self.draft(draft, branch="perf/save-memory", title=title)

    def test_build_and_preference_tests_cannot_stand_in_for_issue_results(self):
        body = (
            "Fixes JaxeMaster/Jaxe#209\nFixes #205\n"
            "Resolves https://github.com/JaxeMaster/Jaxe/issues/366\nClosed: #370\n"
            + DRAFT.replace(
                "A saved cap of 30 reset to 60 before the fix and now stays at 30.",
                "Release build passed. The setting clamps 1.25 correctly. Gameplay untested.",
            )
        )
        output = self.draft(body=body, expected=1)
        for issue in (209, 205, 366, 370):
            self.assertIn(f"#{issue}", output)

    def test_each_closing_reference_needs_its_own_visible_outcome(self):
        body = "Fixes #12, resolves JaxeMaster/Jaxe#123\n" + DRAFT.replace(
            "## Verification", "## Verification\n- Outcome #123 — The saved cap survived a restart."
        )
        for non_result in (
            "<!-- - Outcome #12 — The old profile loaded. -->",
            "```text\n- Outcome #12 — The old profile loaded.\n```",
            "- Outcome #12 — pending",
            "- Outcome #12 — <before and after at the point of use>",
            "- Outcome #12 — Not tested.",
            "- Outcome #12 —",
        ):
            with self.subTest(non_result=non_result):
                draft = body.replace("## Verification", "## Verification\n" + non_result)
                self.assertIn("#12", self.draft(body=draft, expected=1))
        self.draft(body=body.replace("Fixes #12,", "Refs #12,"))
        self.draft(body=body.replace("## Verification", "## Verification\n- Outcome #12 — Old profiles keep 30 FPS."))
        self.draft(body=body + "\n- Outcome #12 — Outside verification.", expected=1)

    def test_ready_check_requires_the_tested_head_result_and_control(self):
        head = "abcdef1234" * 4
        args = ("--head", head)
        result = "- Outcome — Reloading a saved 30 FPS cap returned 60 on base and 30 on head."
        control = "- Control — A fresh profile still starts at 60 FPS."
        proof = f"Tested `{head[:9]}` against 1234567.\n{result}\n{control}"
        body = DRAFT.replace("## Verification", "## Verification\n" + proof)
        self.draft(body=body, extra=args)
        self.draft(body="Fixes #12\n" + body.replace("Outcome —", "Outcome #12 —"), extra=args)
        self.draft(body=body.replace(head[:9], head), extra=args)
        self.draft(body=body, extra=("--head", "abc"), expected=1)
        for missing in (head[:9], result, control):
            with self.subTest(missing=missing):
                self.draft(body=body.replace(missing, ""), extra=args, expected=1)
        self.draft(body=body.replace(head[:9], "abcdef1239"), extra=args, expected=1)
        self.draft(body=body.replace(control, "- Control — TODO"), extra=args, expected=1)
        self.draft(body=body.replace(control, "- Control — <nearby case and observed result>"), extra=args, expected=1)

    def test_examples_and_nonclosing_references_are_not_closure_requests(self):
        examples = "Refs #12\n<!-- Fixes #1 -->\nUse `Fixes #2` only after testing.\n```\nCloses #3\n```\n"
        self.draft(body=examples + DRAFT)

    def test_unfilled_github_template_cannot_pass_as_evidence(self):
        template = SKILLS.parents[1] / ".github/pull_request_template.md"
        output = self.draft(body=template.read_text(encoding="utf-8"), extra=("--performance",), expected=1)
        for heading in ("Problem", "Change", "Verification", "Performance", "Risks and rollback"):
            self.assertIn(f"Fill in ## {heading}", output)

    def test_leaks_are_flagged_without_echo(self):
        for private in [r"C:\Users\tester\private.log", "https://example.org/report?sig=private"]:
            output = self.draft(body=DRAFT + f"\n<!-- {private} -->", expected=1)
            self.assertNotIn(private, output)

    def test_scoped_plan_deduplicates_crates(self):
        output = self.invoke(
            PLAN,
            r"crates\jaxe-gpu\src\draw.rs",
            "crates/jaxe-gpu/src/heaps.rs",
            "shaders/a.hlsl",
            "release/jaxe.ps1",
            "unknown.cfg",
        )
        self.assertEqual(output.count("cargo test --locked -p jaxe-gpu --lib"), 1)
        self.assertIn("cargo test --locked -p jaxe-shader --lib", output)
        self.assertIn("unknown.cfg", output)
        self.assertEqual(list(self.work.iterdir()), [])

    def test_git_selection_in_disposable_repository(self):
        def git(*args):
            return subprocess.check_output(
                [
                    "git",
                    "-c",
                    "core.hooksPath=disabled",
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=test@example.invalid",
                    "-c",
                    "commit.gpgSign=false",
                    *args,
                ],
                cwd=self.work,
            )

        git("init", "--quiet")
        (self.work / "root.txt").write_text("base")
        git("add", "root.txt")
        git("commit", "-qm", "Base fixture")
        self.invoke(PLAN, expected=2)
        (self.work / "branch.txt").write_text("committed")
        git("add", "branch.txt")
        git("commit", "-qm", "Branch fixture")
        (self.work / "root.txt").write_text("staged")
        git("add", "root.txt")
        (self.work / "root.txt").write_text("base")
        (self.work / "branch.txt").write_text("unstaged")
        (self.work / "new.txt").write_text("untracked")
        before = git("status", "--porcelain")
        output = self.invoke(PLAN, "--base", "HEAD~1")
        for path in ("new.txt", "root.txt", "branch.txt"):
            self.assertIn(path, output)
        self.assertEqual(git("status", "--porcelain"), before)


if __name__ == "__main__":
    unittest.main()
