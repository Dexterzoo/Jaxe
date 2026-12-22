"""Compare Jaxe translations on a local shader corpus without launching gameplay."""
import argparse
from collections import Counter
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def compare(left, right, expected=None):
    a = {p.name for p in left.glob("*.dxil")}
    b = {p.name for p in right.glob("*.dxil")}
    if not a or not b:
        raise ValueError("Both builds must emit DXIL")
    if expected is not None and len(a) != expected:
        raise ValueError(f"Expected {expected} baseline files but found {len(a)}")
    changed = [key for key in sorted(a & b) if (left / key).read_bytes() != (right / key).read_bytes()]
    return dict(baseline=len(a), candidate=len(b), missing=sorted(a - b), added=sorted(b - a),
                changed=changed, identical=len(a & b) - len(changed))


def coverage(log):
    """Account for input records even when no backend produced output."""
    rows = []
    for line in log.read_text(encoding="utf-8", errors="replace").splitlines():
        if line.startswith("JAXE_COVERAGE "):
            key, total, emitted, duplicate, errors = line.split()[1:]
            total, emitted = int(total), int(emitted)
            state = ("duplicate" if int(duplicate) else
                     "complete" if total and total == emitted and not int(errors) else "missing")
            rows.append(dict(input=key, programs=total, emitted=emitted, state=state))
    return sorted(rows, key=lambda row: (row["input"], row["state"]))


def input_audit(rows, output):
    # Jobs can finish in any order. Several containers can share a DXIL
    # program and only one of them wins the translator's duplicate check.
    counts = {side: Counter(row["input"] for row in data) for side, data in rows.items()}
    incomplete = []
    for side, data in rows.items():
        log = (output / (side + ".log")).read_text(encoding="utf-8", errors="replace")
        totals = re.findall(r"^containers\s+(\d+) \((\d+) duplicates skipped\)", log, re.M)
        # A pair of equally truncated logs can still have matching input keys.
        observed = len(data), sum(r["state"] == "duplicate" for r in data)
        if len(totals) != 1 or tuple(map(int, totals[0])) != observed:
            incomplete.append(side)
    return dict(missing_inputs=dict(counts["a"] - counts["b"]),
                added_inputs=dict(counts["b"] - counts["a"]),
                incomplete_summaries=incomplete)


def inventory(left, right, expected):
    def names(root):
        return {p.name for p in root.glob("*.dxil")}
    return dict(missing_both=sorted(expected - names(left) - names(right)),
                missing_baseline=sorted(expected - names(left)),
                missing_candidate=sorted(expected - names(right)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("corpus", type=Path)
    parser.add_argument("--expected", type=int, help="known baseline file count")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--jobs", type=int, default=24)
    parser.add_argument("--inventory", type=Path, help="independent list of expected DXIL filenames")
    args = parser.parse_args()
    if args.jobs < 1 or args.output.exists():
        parser.error("Use a positive job count and a new private report directory")
    args.output.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as work:
        for name, engine in (("a", args.baseline), ("b", args.candidate)):
            dest = Path(work) / name
            dest.mkdir()
            env = dict(os.environ, JAXE_CORPUS_COVERAGE="1", JAXE_EMIT_DUMP=str(dest), JAXE_PRELOAD_THREADS=str(args.jobs))
            with (args.output / (name + ".log")).open("wb") as stream:
                subprocess.run([engine.resolve(strict=True), "translate", "--list", "--jobs",
                                str(args.jobs), args.corpus.resolve(strict=True)], env=env,
                               stdout=stream, stderr=subprocess.STDOUT, check=True)
        a, b = Path(work) / "a", Path(work) / "b"
        rows = {name: coverage(args.output / (name + ".log")) for name in ("a", "b")}
        expected = set()
        if args.inventory:
            expected = set(args.inventory.read_text(encoding="utf-8-sig").split())
            if not expected or any(Path(x).name != x or not x.endswith(".dxil") for x in expected):
                raise ValueError("Provide one DXIL filename per line")
        inputs = input_audit(rows, args.output)
        audit = dict(inputs=rows, **inputs, **inventory(a, b, expected))
        (args.output / "coverage.json").write_text(json.dumps(audit, indent=2), encoding="utf-8")
        result = compare(a, b, args.expected)
    (args.output / "comparison.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    print("Identical DXIL files", result["identical"])
    print("Candidate input records", len(rows["b"]), "Missing from both", len(audit["missing_both"]))
    if not all(rows.values()):
        print("Both builds must report input coverage")
        return 2
    if any(inputs.values()):
        print("Input identities, multiplicities or translator totals differ. See coverage.json")
        return 1
    if (audit["missing_candidate"] or audit["missing_baseline"] or
            any(r["state"] == "missing" for data in rows.values() for r in data)):
        return 1
    return int(any(result[k] for k in ("missing", "added", "changed")))


if __name__ == "__main__":
    sys.exit(main())
