"""Replay issue events with a simulated GitHub CLI. No network or credentials."""

import json
import runpy
import subprocess
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
TRIAGE = runpy.run_path(str(ROOT / ".github/scripts/issue_labels.py"))["triage"]
REPO = "repos/example/project"
ISSUE = REPO + "/issues/42"
LOG = "[logs](https://github.com/user-attachments/files/123/jaxe-share-42.zip)"


class IssueLabelsTests(unittest.TestCase):
    def setUp(self):
        self.issue = {"state": "open", "user": {"id": 7}, "body": None, "comments": 0}
        self.comments = []
        self.labels = [{"name": "needs-logs"}]
        self.writes = []

    def gh(self, command, *, input):
        self.assertEqual(command[:2], ["gh", "api"])
        path, args = command[2], command[3:]
        if not args and path == ISSUE:
            return json.dumps(self.issue)
        if args == ["--paginate", "--slurp"]:
            if path == ISSUE + "/comments?per_page=100":
                return json.dumps(self.comments)
            self.assertEqual(path, REPO + "/labels?per_page=100")
            return json.dumps([self.labels])
        if args == ["--method", "DELETE"]:
            self.writes.append(("DELETE", path))
        else:
            self.assertEqual(args, ["--method", "POST", "--input", "-"])
            self.writes.append((path, json.loads(input)))
        return "[]"

    def replay(self, *labels, action="opened"):
        self.writes.clear()
        self.issue["labels"] = [{"name": name} for name in labels]
        self.issue["comments"] = sum(map(len, self.comments))
        event = {"action": action, "issue": {"number": 42}}
        with patch.object(subprocess, "check_output", self.gh):
            TRIAGE(REPO, event)
        return self.writes

    def test_cli_bug_creates_missing_label_and_appends_without_replacing(self):
        self.labels.clear()
        self.issue["body"] = "<!-- jaxe:bug -->\r\nThe launcher closed."
        create, add = self.replay("help wanted")
        self.assertEqual(create[0], REPO + "/labels")
        self.assertEqual(create[1]["name"], "needs-logs")
        self.assertEqual(add, (ISSUE + "/labels", {"labels": ["bug", "needs-logs"]}))
        self.assertEqual(self.replay("bug", "needs-logs", "help wanted"), [])

    def test_feature_and_reviewed_bug_skip_log_requests(self):
        self.issue["body"] = "<!-- jaxe:enhancement -->\nAdd an option."
        self.assertEqual(self.replay(), [(ISSUE + "/labels", {"labels": ["enhancement"]})])
        self.assertEqual(self.replay("enhancement"), [])
        self.issue["body"] = "<!-- jaxe:bug -->\n<!-- jaxe:logs-reviewed -->\nEvidence summarized."
        self.assertEqual(self.replay(), [(ISSUE + "/labels", {"labels": ["bug"]})])

    def test_an_author_can_summarize_reviewed_logs_in_a_follow_up(self):
        self.comments = [[{"user": {"id": 7}, "body": "Evidence summary\n<!-- jaxe:logs-reviewed -->"}]]
        self.assertEqual(
            self.replay("bug", "needs-logs", action="created"),
            [("DELETE", ISSUE + "/labels/needs-logs")],
        )

    def test_form_bug_needs_a_real_upload_link(self):
        for body in (
            None,
            "jaxe-logs.zip",
            "https://github.com/example/project/releases/download/v1/build.zip",
            "https://github.com/user-attachments/files/22/example.zip.png",
            "https://example.org/files/22/run.log",
        ):
            with self.subTest(body=body):
                self.issue["body"] = body
                self.assertEqual(self.replay("bug"), [(ISSUE + "/labels", {"labels": ["needs-logs"]})])
        for body in (LOG, "https://github.com/example/project/files/45/run-42.log.err"):
            self.issue["body"] = body
            self.assertEqual(self.replay("bug"), [])

    def test_only_reporter_evidence_on_any_page_clears_the_label(self):
        self.comments = [[{"user": {"id": 8}, "body": LOG}]]
        self.assertEqual(self.replay("bug", "needs-logs", action="created"), [])
        self.comments.append([{"user": {"id": 7}, "body": LOG}])
        self.assertEqual(
            self.replay("bug", "needs-logs", action="edited"),
            [("DELETE", ISSUE + "/labels/needs-logs")],
        )
        self.comments.pop()
        self.assertEqual(
            self.replay("bug", action="deleted"), [(ISSUE + "/labels", {"labels": ["needs-logs"]})]
        )

    def test_no_reclassification_from_edits_quotes_or_arbitrary_labels(self):
        for body in ("<!-- jaxe:invalid -->", "Example\n<!-- jaxe:bug -->", "Bug report"):
            self.issue["body"] = body
            self.assertEqual(self.replay(), [])
        self.issue["body"] = "<!-- jaxe:bug -->"
        self.assertEqual(self.replay("enhancement"), [])
        self.assertEqual(self.replay(action="edited"), [])
        self.assertEqual(
            self.replay("needs-logs", action="unlabeled"), [("DELETE", ISSUE + "/labels/needs-logs")]
        )

    def test_closed_reports_and_pull_requests_are_ignored(self):
        self.issue["state"] = "closed"
        self.assertEqual(self.replay("bug"), [])
        self.issue.update(state="open", pull_request={})
        self.assertEqual(self.replay("bug"), [])
