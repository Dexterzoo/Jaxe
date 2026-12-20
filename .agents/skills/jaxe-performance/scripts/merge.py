"""Check pre-merge evidence. Run the trusted target's copy from the repository root."""

import argparse
import csv
import json
import re
import subprocess
from pathlib import Path

import compare


def engine_path(path):
    path = path.lower()
    if path.endswith(".md") or re.match(r"(apps|crates)/[^/]+/(tests|benches)/", path):
        return False
    return (
        path.startswith(("apps/", "crates/", "shaders/", ".cargo/"))
        or path in {"cargo.toml", "cargo.lock", "rust-toolchain.toml"}
        or path.endswith((".dll", ".asi", ".hlsl", ".hlsli", ".exe"))
    )


def engine_changed(base, head):
    # Keep both sides of renames. Do not rely on the PR title, labels or author's assessment.
    paths = subprocess.check_output(
        ["git", "diff", "--name-only", "--no-renames", "-z", f"{base}...{head}", "--"]
    ).decode("utf-8", errors="surrogateescape").split("\0")
    compare.require(any(paths), "no changes found for this revision pair")
    return any(engine_path(path) for path in paths)


def check_drive(root, base, head, engine):
    builds = json.loads((root / "builds.json").read_text(encoding="utf-8-sig"))
    compare.require(isinstance(builds, dict), "expected a build record")
    compare.require(
        builds.get("base") == base and builds.get("head") == head,
        "measurements belong to a different base or head",
    )
    variable = builds.get("variable", "engine")
    compare.require(isinstance(variable, str), "invalid comparison variable")
    compare.require(not engine or variable == "engine", "engine changes need two measured builds")
    report = compare.compare(root, variable)
    compare.require(
        report["engines"] == {side: builds.get(side) for side in "AB"},
        "recorded build hashes do not match the measured engines",
    )
    print(report["status"], *report["failures"], *report["review"])
    return report["status"] == "TIMING_CLEAR"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", required=True, help="Full current target SHA")
    parser.add_argument("--head", required=True, help="Full reviewed source SHA")
    evidence = parser.add_mutually_exclusive_group()
    evidence.add_argument("--no-gameplay", metavar="REASON", help="Explain a non-engine change with no gameplay effect")
    evidence.add_argument(
        "--functional", nargs=3, metavar=("REASON", "OUTCOME", "CONTROL"),
        help="For a low-risk change with no performance goal, explain why and give two observed results",
    )
    evidence.add_argument("--drive", action="append", type=Path, help="Private comparison directory")
    args = parser.parse_args()
    if not all(re.fullmatch("[0-9a-f]{40}", sha) for sha in (args.base, args.head)):
        parser.error("Use full lowercase base and head commit IDs.")
    try:
        engine = engine_changed(args.base, args.head)
        if args.functional:
            reason, outcome, control = (item.strip() for item in args.functional)
            compare.require(reason and outcome and control, "give a functional rationale, outcome and control")
            print("FUNCTIONAL - reviewer evidence only. Timing was not evaluated.")
            print(f"Reason: {reason}\nOutcome: {outcome}\nControl: {control}")
            return 0
        if args.no_gameplay and args.no_gameplay.strip():
            compare.require(not engine, "engine changes need --functional evidence or matched benchmarks")
            print("No engine paths detected. Verify the stated reason and any non-gameplay benchmarks.")
            return 0
        compare.require(args.drive, "supply --functional evidence, --drive benchmarks or a --no-gameplay reason")
        clear = True
        for index, root in enumerate(args.drive, 1):
            print(f"Drive {index}", end=" ")
            if not check_drive(root, args.base, args.head, engine):
                clear = False
        compare.require(clear, "resolve every regression or review finding before merging")
    except (ValueError, OSError, csv.Error, OverflowError, subprocess.CalledProcessError) as exc:
        print(f"HOLD - {exc}")
        return 1
    print("Verify workload coverage, memory, stability and visual results separately.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
