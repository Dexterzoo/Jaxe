"""Compare Jaxe translations on a local shader corpus without launching gameplay."""
import argparse
import json
import os
from pathlib import Path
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("corpus", type=Path)
    parser.add_argument("--expected", type=int, help="known baseline file count")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--jobs", type=int, default=24)
    args = parser.parse_args()
    if args.jobs < 1 or args.output.exists():
        parser.error("Use a positive job count and a new private report directory")
    args.output.mkdir(parents=True)
    with tempfile.TemporaryDirectory() as work:
        for name, engine in (("a", args.baseline), ("b", args.candidate)):
            dest = Path(work) / name
            dest.mkdir()
            env = dict(os.environ, JAXE_EMIT_DUMP=str(dest), JAXE_PRELOAD_THREADS=str(args.jobs))
            with (args.output / (name + ".log")).open("wb") as stream:
                subprocess.run([engine.resolve(strict=True), "translate", "--list", "--jobs",
                                str(args.jobs), args.corpus.resolve(strict=True)], env=env,
                               stdout=stream, stderr=subprocess.STDOUT, check=True)
        result = compare(Path(work) / "a", Path(work) / "b", args.expected)
    (args.output / "comparison.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    print("Identical DXIL files", result["identical"])
    return int(any(result[k] for k in ("missing", "added", "changed")))


if __name__ == "__main__":
    sys.exit(main())
