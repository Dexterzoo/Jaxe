"""List incoming Git objects and review hints. Never checks out files or grants clearance."""

import argparse
import json
from pathlib import PurePosixPath
import re
import subprocess
import sys


# First matching line in the proposed blob, including unchanged context.
SIGNALS = {
    "filesystem": r"remove_(?:dir|file)|remove-item|deletefile|removedirectory|\.unlink\(|shutil\.rmtree|format-volume|set-content|fs::(?:rename|write)|encrypt",
    "credentials": r"credential|password|(?:gh|github|access)_token|private.key|\.ssh|cryptunprotectdata|login data|\.aws",
    "network": r"https?://|reqwest|tcpstream|udpsocket|webclient|invoke-(?:webrequest|restmethod)|download(?:file|string)|winhttp|curl\b",
    "process": r"command::new|createprocess|shellexecute|start-process|invoke-expression|powershell|cmd\.exe|subprocess|loadlibrary|writeprocessmemory",
    "persistence": r"scheduledtask|schtasks|currentversion\\run|regsetvalue|hkey_|hk(?:lm|cu):|createservice|runas\b|mppreference",
    "concealment": r"frombase64|encodedcommand|include_bytes!|[\u200b-\u200f\u202a-\u202e\u2066-\u2069]",
}
PATTERNS = {name: re.compile(pattern, re.I) for name, pattern in SIGNALS.items()}


def git(*args):
    return subprocess.check_output(
        ["git", "--no-pager", "--no-lazy-fetch", "--no-replace-objects", *args],
        stderr=subprocess.DEVNULL,
    )


def verify(oid, kinds, width):
    if len(oid) != width or not re.fullmatch(r"[a-f0-9]+", oid):
        raise ValueError("use full lowercase object IDs")
    if git("cat-file", "-t", oid).strip() not in kinds:
        raise ValueError("unexpected Git object type")


def path_flags(name, modes):
    path = PurePosixPath(name.lower())
    if path.name in {"agents.md", "claude.md", ".gitattributes", ".gitmodules"} or set(
        path.parts
    ) & {".agents", ".codex", ".github", ".vscode", ".githooks"}:
        yield "policy"
    if path.name in {"build.rs", "cmakelists.txt", "makefile", "rust-toolchain.toml"} or ".cargo" in path.parts:
        yield "build"
    if path.name in {"cargo.toml", "cargo.lock", ".gitmodules"} or "vendor" in path.parts:
        yield "dependency"
    if path.suffix in {".ps1", ".psm1", ".bat", ".cmd", ".sh", ".py", ".js", ".vbs"}:
        yield "script"
    if path.suffix in {".exe", ".dll", ".msi", ".lib", ".so", ".zip", ".7z", ".lnk"}:
        yield "payload"
    for mode, flag in [("120000", "symlink"), ("160000", "submodule"), ("100755", "executable")]:
        if mode in modes:
            yield flag


def inspect_blob(oid, flags):
    if int(git("cat-file", "-s", oid)) > 4 * 1024 * 1024:
        flags.append("over-size-limit")
        return {}
    raw = git("cat-file", "blob", oid)
    if raw.startswith(b"version https://git-lfs.github.com/spec/"):
        flags.append("lfs-pointer")
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        flags.append("opaque")
        return {}
    if "\0" in text:
        flags.append("opaque")
        return {}
    return {
        label: text.count("\n", 0, match.start()) + 1
        for label, pattern in PATTERNS.items()
        if (match := pattern.search(text))
    }


def inventory(base, head, direct):
    algorithm = git("rev-parse", "--show-object-format").strip()
    width = {b"sha1": 40, b"sha256": 64}.get(algorithm)
    verify(base, {b"commit"}, width)
    verify(head, {b"commit", b"tree"} if direct else {b"commit"}, width)
    start = base
    if not direct:
        bases = git("merge-base", "--all", base, head).decode("ascii").splitlines()
        if len(bases) != 1:
            raise ValueError("review the ambiguous merge base separately")
        start = bases[0]

    fields = git(
        "diff-tree", "--no-commit-id", "--raw", "--no-abbrev", "-r", "-z",
        "--no-renames", "--no-textconv", "--no-ext-diff", "--ignore-submodules=none",
        start, head, "--",
    ).split(b"\0")
    if fields.pop() or len(fields) % 2:
        raise ValueError("incomplete Git inventory")
    rows = []
    for header, raw_path in zip(fields[::2], fields[1::2]):
        old, new, before, after, change = header[1:].decode("ascii").split()
        path = raw_path.decode("utf-8", errors="surrogateescape")
        flags = list(path_flags(path, (old, new)))
        signals = inspect_blob(after, flags) if new in {"100644", "100755"} else {}
        rows.append({
            "path": path, "change": change, "modes": [old, new], "objects": [before, after],
            "flags": flags, "signals": signals,
        })
    return {"status": "REVIEW REQUIRED", "base": base, "head": head, "from": start, "files": rows}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", required=True, help="trusted target commit")
    parser.add_argument("--head", required=True, help="source commit or integrated tree with --direct")
    parser.add_argument("--direct", action="store_true", help="compare directly against the target")
    args = parser.parse_args()
    try:
        report = inventory(args.base, args.head, args.direct)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        reason = str(error) if isinstance(error, ValueError) else "check Git and local objects"
        print(f"HOLD: inventory failed, {reason}", file=sys.stderr)
        sys.exit(2)
    print(json.dumps(report, indent=2, ensure_ascii=True))


if __name__ == "__main__":
    main()
