"""Check optimized replacement DXIL for record reads on the status path."""

import argparse
import re
import subprocess
from pathlib import Path


# Keep the two already guarded WithFar shaders as positive controls.
PROGRAMS = (
    "306e8053bb5c7b83", "3592426e3e9142d8", "36f04a4ed0ad1d9b",
    "3adb6fc86da11a5b", "3d121c93c7f9a057", "9ac4b1d124bf5473",
    "a1b20bc47e3c9597", "a74a0746279f960d", "aeb93e0888250bd3",
    "b58eb3ca6ee46427", "be59cd593738e557", "f22a76fcb967ee59",
)
QUERY = re.compile(
    r"@dx\.op\.rayQuery_State\w+\.\w+\(i32 \d+, i32 (%\d+).*?; RayQuery_Committed(\w+)\("
)


def check(assembly):
    """Count attribute reads sharing a block with the same query's status.

    CommittedRayT can supply the ray's extent on a miss. Only the triangle
    and instance record fields need the triangle branch in these programs.
    This checks the observed compiler failure, not arbitrary control flow.
    """
    attributes = statuses = unsafe = 0
    for block in re.split(r"^; <label>:\d+\b[^\n]*", assembly, flags=re.MULTILINE):
        ops = QUERY.findall(block)
        checked = {handle for handle, field in ops if field == "Status"}
        statuses += len(checked)
        for handle, field in ops:
            if field.startswith(("Instance", "Geometry", "Primitive", "Triangle")):
                attributes += 1
                unsafe += handle in checked
    if not statuses or not attributes:
        raise ValueError("no query status or attribute calls found in DXC output")
    return attributes, unsafe


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path, help="built shader-replace folder")
    parser.add_argument("--dxc", default="dxc")
    args = parser.parse_args()
    files = [f"{key}.compute.dxil" for key in PROGRAMS]
    files.extend(f"gather-verify/{key}.compute.dxil" for key in ("3592426e3e9142d8", "b58eb3ca6ee46427"))
    files.append("radeon-lighting/f22a76fcb967ee59.compute.dxil")
    failures = []
    for name in files:
        asm = subprocess.check_output([args.dxc, "-dumpbin", args.folder / name], text=True)
        total, bad = check(asm)
        print(f"{name}  {bad} of {total} reads in the status block")
        if bad:
            failures.append(name)
    if failures:
        raise SystemExit(f"{len(failures)} shaders read attributes in the status block")


if __name__ == "__main__":
    main()
