"""Read-only Jaxe PR preflight. Pass --head for submission checks. No Git or network calls."""

import argparse
import re
from pathlib import Path

KINDS = r"fix|perf|feat|test|docs|refactor|build|chore"
SLUG = r"[a-z0-9]+(?:-[a-z0-9]+)*"
CLOSING = re.compile(
    r"\b(?:fix(?:es|ed)?|close[sd]?|resolve[sd]?)\b:?[ \t]+"
    r"(?:https://github\.com/JaxeMaster/Jaxe/issues/|(?:JaxeMaster/Jaxe)?#)([1-9][0-9]*)\b",
    re.IGNORECASE,
)


def filled(value):
    return bool(re.search(r"\w", value)) and not re.fullmatch(
        r"(?i)[\W_]*(todo|tbd|n/a|pending|fill in)[\W_]*", value
    )


def has_result(value):
    return filled(value) and not re.fullmatch(
        r"(?i)\s*<[^<>]+>\s*|[\W_]*(untested|unverified|not tested|not run|skipped)[\W_]*", value
    )


def review_checks(visible, verification, head):
    # Check the evidence supplied, never infer that a test passed from the text.
    prose = re.sub(r"`+[^`\n]+`+", "", visible)
    closed = set(CLOSING.findall(prose))
    outcomes = {
        issue for issue, result in re.findall(
            r"(?im)^[ \t]*[-*] +Outcome(?: +#([1-9][0-9]*))? +[-—] +(.+)$", verification
        ) if has_result(result)
    }
    for issue in sorted(closed - outcomes):
        yield f"Give an observed Outcome #{issue} in Verification or use Refs #{issue}."
    if head is None:
        return
    tested = re.findall(r"(?im)^Tested +`?([0-9a-f]{7,40})\b", verification)
    if not re.fullmatch(r"[0-9a-fA-F]{40}", head):
        yield "Pass the full Git commit SHA to --head."
    elif not any(head.lower().startswith(sha.lower()) for sha in tested):
        yield "Record the tested head in Verification. Rerun affected checks if it changed."
    if not outcomes:
        yield "Include an Outcome bullet with the observed behavior in Verification."
    controls = re.findall(r"(?im)^[ \t]*[-*] +Control +[-—] +(.+)$", verification)
    if not any(has_result(control) for control in controls):
        yield "Include a Control bullet with the nearby case and its observed result."


def check(branch, title, body, performance, head=None):
    if not re.fullmatch(rf"(?:{KINDS})/{SLUG}", branch):
        yield "Use type/lowercase-hyphenated-topic for new branches."
    pattern = rf"(?:{KINDS})\({SLUG}\): (?!wip |todo )[a-z][a-z-]*(?: \S+)+"
    if not re.fullmatch(pattern, title) or title.endswith("."):
        yield "Use type(scope): action and effect, e.g. fix(launcher): restore the saved frame cap"
    required = ["Problem", "Change", "Verification", "Risks and rollback"]
    if performance or branch.startswith("perf/") or title.startswith("perf("):
        required.insert(3, "Performance")
    # Examples in comments or fenced snippets do not fill out a draft.
    visible = re.sub(r"<!--.*?(?:-->|\Z)", "", body, flags=re.DOTALL)
    visible = re.sub(r"(?ms)^ *(```|~~~).*?(?:^ *\1[^\n]*|\Z)", "", visible)
    headings = list(re.finditer(r"(?m)^##[ \t]+(.+?)\s*$", visible))
    expected_order = [h[1].strip() for h in headings if h[1].strip() in required]
    if sorted(expected_order) == sorted(required) and expected_order != required:
        yield "Use section order " + " / ".join(required) + "."
    verification = ""
    for section in required:
        matches = [i for i, h in enumerate(headings) if h[1].strip() == section]
        if len(matches) != 1:
            yield f"Expected one ## {section} section."
            continue
        i = matches[0]
        end = headings[i + 1].start() if i + 1 < len(headings) else len(visible)
        value = visible[headings[i].end() : end].strip()
        if section == "Verification":
            verification = value
        if not filled(value):
            yield f"Fill in ## {section} with evidence or an explicit limitation."
    yield from review_checks(visible, verification, head)
    # Inspect the entire payload including hidden comments. Do not echo matches.
    if re.search(
        r"(?i)(?:\b[a-z]:[\\/]|/home/|/Users/|file://|\\\\[^\\\s]+\\|"
        r"[?&](?:sig|signature|token|X-Amz-Signature)=|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_)",
        title + "\n" + body,
    ):
        yield "Remove local paths, private links or credentials before sharing."


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--branch", required=True)
    parser.add_argument("--title", required=True)
    parser.add_argument("--body", required=True, type=Path)
    parser.add_argument("--performance", action="store_true")
    parser.add_argument("--head", help="Full SHA of the candidate being submitted")
    args = parser.parse_args()
    try:
        problems = list(
            check(
                args.branch, args.title, args.body.read_text(encoding="utf-8-sig"),
                args.performance, args.head,
            )
        )
    except (OSError, UnicodeError) as exc:
        parser.error(str(exc))
    for problem in problems:
        print(problem)
    if not problems:
        stage = "Submission" if args.head else "Draft"
        print(f"{stage} structure checked. Review the diff, test results and privacy separately.")
    return int(bool(problems))


if __name__ == "__main__":
    raise SystemExit(main())
