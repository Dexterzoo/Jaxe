"""Label Jaxe issues using the current report and its author's replies."""

import json
import os
import re
import subprocess
from pathlib import Path

KINDS = {"<!-- jaxe:bug -->": "bug", "<!-- jaxe:enhancement -->": "enhancement"}
NEEDS_LOGS = "needs-logs"
# Only recognize GitHub file uploads. Never follow links or inspect an archive.
UPLOAD = re.compile(
    r"https://github\.com/(?:user-attachments|[\w.-]+/[\w.-]+)/files/\d+/"
    r"[^/\s?#<>]+?\.(?:zip|7z|txt|log(?:\.err)?)(?=$|[\s)>,?#])",
    re.IGNORECASE,
)


def has_logs(text):
    reviewed = "<!-- jaxe:logs-reviewed -->" in text.splitlines()
    return reviewed or bool(UPLOAD.search(text))


def api(path, *args, data=None):
    command = ["gh", "api", path, *args]
    payload = None
    if data is not None:
        command.extend(["--method", "POST", "--input", "-"])
        payload = json.dumps(data).encode()
    return json.loads(subprocess.check_output(command, input=payload))


def items(path):
    for page in api(path + "?per_page=100", "--paginate", "--slurp"):
        yield from page


def ensure_log_label(repo):
    path = repo + "/labels"
    if any(label["name"] == NEEDS_LOGS for label in items(path)):
        return
    try:
        api(
            path,
            data={
                "name": NEEDS_LOGS,
                "color": "fbca04",
                "description": "Waiting for logs from the reporter",
            },
        )
    except subprocess.CalledProcessError:
        # Another issue may have created it at the same time.
        api(path + "/" + NEEDS_LOGS)


def triage(repo, event):
    path = f"{repo}/issues/{event['issue']['number']}"
    issue = api(path)
    if "pull_request" in issue or issue["state"] != "open":
        return

    labels = {label["name"] for label in issue["labels"]}
    body = issue["body"] or ""
    additions = []
    # Forms supply the label directly. Only classify CLI submissions at creation
    # so a later edit or reply cannot undo a maintainer's classification.
    if event["action"] == "opened" and labels.isdisjoint(KINDS.values()):
        kind = KINDS.get(body.partition("\n")[0].strip())
        if kind:
            additions.append(kind)

    is_bug = "bug" in labels or "bug" in additions
    missing = is_bug and not has_logs(body)
    if missing and issue["comments"]:
        missing = not any(
            has_logs(comment["body"] or "")
            for comment in items(path + "/comments")
            if comment["user"] and issue["user"] and comment["user"]["id"] == issue["user"]["id"]
        )

    if missing and NEEDS_LOGS not in labels:
        ensure_log_label(repo)
        additions.append(NEEDS_LOGS)
    elif not missing and NEEDS_LOGS in labels:
        api(path + "/labels/" + NEEDS_LOGS, "--method", "DELETE")
    if additions:
        # Append only the fixed names above, preserving unrelated labels.
        api(path + "/labels", data={"labels": additions})


if __name__ == "__main__":
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    triage("repos/" + os.environ["GITHUB_REPOSITORY"], event)
