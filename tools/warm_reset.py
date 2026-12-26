"""Preview, isolate or restore warm pipeline state with Jaxe closed."""
import argparse
import json
from pathlib import Path
import stat
import uuid

FILES = {"used-pipelines.txt", "drawn-pipelines.txt", "graphics-waits-v1.txt",
         "hot-pipelines.txt", "slow-compute-keys.txt", "warm-order-v1.txt",
         "recent-order-v1.txt"}


def regular(path, directory=False):
    mode = path.lstat()
    if stat.S_ISLNK(mode.st_mode) or getattr(mode, "st_file_attributes", 0) & 0x400:
        raise ValueError(f"Refusing a link or reparse point at {path.name}")
    if not (stat.S_ISDIR(mode.st_mode) if directory else stat.S_ISREG(mode.st_mode)):
        raise ValueError(f"Unexpected file type at {path.name}")


def transfer(root, *, apply=False, restore=None):
    regular(root, True)
    source = root
    destination = root / ("warm-backup-" + uuid.uuid4().hex)
    names = sorted(p.name for p in root.iterdir() if p.name in FILES)
    if restore:
        if restore.parent.resolve() != root.resolve() or not restore.name.startswith("warm-backup-"):
            raise ValueError("Select a backup directly inside the pipelines folder")
        regular(restore, True)
        regular(restore / "manifest.json")
        names = json.loads((restore / "manifest.json").read_text(encoding="utf-8"))
        if not isinstance(names, list) or not set(names) <= FILES or len(names) != len(set(names)):
            raise ValueError("Invalid warm-state manifest")
        source, destination = restore, root
    for name in names:
        regular(source / name)
        if (destination / name).exists() or (destination / name).is_symlink():
            raise FileExistsError(name)
    if not apply or not names:
        return names, None
    if not restore:
        destination.mkdir()
        (destination / "manifest.json").write_text(json.dumps(names), encoding="utf-8")
    moved = []
    try:
        for name in names:
            (source / name).rename(destination / name)
            moved.append(name)
    except OSError:
        for name in reversed(moved):
            (destination / name).rename(source / name)
        raise
    return names, destination


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pipelines", type=Path)
    parser.add_argument("--restore", type=Path)
    parser.add_argument("--apply", action="store_true", help="move selected files after closing the game")
    args = parser.parse_args()
    names, dest = transfer(args.pipelines, apply=args.apply, restore=args.restore)
    print("Moved to" if dest else "Preview", dest or "", *names, sep="\n")
