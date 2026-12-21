"""Preview an Xbox save-tool ZIP or import it into a new Jaxe save profile."""
import argparse
import json
import os
from pathlib import Path
import re
import stat
import struct
import tempfile
import uuid
import zipfile

TITLE = "7952987A"
ACCOUNT = Path("0009000000000001") / ("00000000-0000-0000-0000-0000" + TITLE.lower())
LIMIT = 512 << 20


def container_dir(name):
    if (not re.fullmatch(r"(?:[a-zA-Z0-9_]+/)*[a-zA-Z0-9_.-]+", name)
            or len(name) > 256 or name.endswith(".") or ".." in name):
        raise ValueError("Invalid container name")
    value = 0xcbf29ce484222325
    for b in name.encode():
        value = (value ^ b) * 0x100000001b3 & 0xffffffffffffffff
    prefix = name.replace("/", "%2F").replace(".", "%2E")[:100]
    return f"{prefix}~{value:016x}"


def manifest(words):
    out = bytearray()
    for word in words:
        if not isinstance(word, str) or "\0" in word or len(word.encode()) > 1024:
            raise ValueError("Invalid manifest field")
        data = word.encode()
        out += struct.pack("<I", len(data)) + data
    return bytes(out)


def validate(archive):
    entries = archive.infolist()
    if len(entries) > 10000 or sum(e.file_size for e in entries) > LIMIT:
        raise ValueError("Export exceeds quota")
    files = {}
    for e in entries:
        path = e.filename.rstrip("/")
        if (not path or e.orig_filename != e.filename or any(p in {"", ".", ".."} for p in path.split("/"))
                or "\\" in path or ":" in path or stat.S_ISLNK(e.external_attr >> 16)
                or e.flag_bits & 1 or path.casefold() in files):
            raise ValueError("Unsafe or duplicate ZIP entry")
        files[path.casefold()] = e
    indices = [e for k, e in files.items() if k.split("/")[-1] == "container-index.json" and k.count("/") <= 1]
    if len(indices) != 1 or indices[0].file_size > 4 << 20:
        raise ValueError("Expected one container-index.json")
    index = json.loads(archive.read(indices[0]).decode("utf-8-sig"))
    title = index["titleId"]
    if isinstance(title, str):
        title = int(title, 16)
    if title != int(TITLE, 16) or index.get("format", "xgamesave-export") != "xgamesave-export":
        raise ValueError("Wrong game or format")
    result, taken, paths = {}, set(), set()
    for slot in index["containers"]:
        name = slot["name"]
        container_dir(name)
        if name.casefold() in taken or not slot["blobs"]:
            raise ValueError("Duplicate or empty container")
        taken.add(name.casefold())
        blobs, seen = [], set()
        for b in slot["blobs"]:
            key, path = b["name"], b["path"]
            entry = files.get(path.casefold())
            if (not key or key.casefold() in seen or not entry or entry.is_dir()
                    or entry.filename != path or entry is indices[0] or entry.file_size > 256 << 20
                    or (key.casefold() == "save game data" and not entry.file_size)
                    or b.get("size", entry.file_size) != entry.file_size or path.casefold() in paths):
                raise ValueError("Duplicate or invalid blob")
            seen.add(key.casefold())
            paths.add(path.casefold())
            blobs.append((key, entry))
        result[name] = (manifest([name, slot.get("displayName", name)] + [k for k, _ in blobs]), blobs)
    if not result:
        raise ValueError("No save slots")
    return result


def import_save(source, home, profile=None):
    if source.stat().st_size > LIMIT:
        raise ValueError("Archive exceeds quota")
    with zipfile.ZipFile(source) as archive:
        slots = validate(archive)
        if profile is None:
            if archive.testzip() is not None:
                raise ValueError("Bad CRC")
            return list(slots)
        if not re.fullmatch(r"[\w .-]{1,24}", profile) or not profile.strip() or profile.strip().casefold() == "default":
            raise ValueError("Invalid profile name")
        home.mkdir(parents=True, exist_ok=True)
        for label in home.glob("*/name.txt"):
            if label.read_text(encoding="utf-8-sig").strip().casefold() == profile.strip().casefold():
                raise ValueError("Profile already exists")
        with tempfile.TemporaryDirectory(dir=home) as tmp:
            stage = Path(tmp) / "new"
            root = stage / "data" / TITLE / "saves" / ACCOUNT
            for name, (info, blobs) in slots.items():
                target = root / container_dir(name) / "v1"
                target.mkdir(parents=True)
                for i, (_, entry) in enumerate(blobs):
                    data = archive.read(entry)
                    (target / str(i)).write_bytes(data)
                    if len(data) != entry.file_size or (target / str(i)).read_bytes() != data:
                        raise ValueError("Blob verification failed")
                (target / "manifest").write_bytes(info)
            (stage / "name.txt").write_text(profile.strip(), encoding="utf-8")
            stage.rename(home / uuid.uuid4().hex)
    return list(slots)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("archive", type=Path)
    p.add_argument("--new-profile", help="Without this option, only validate and list the slots.")
    p.add_argument("--home", type=Path, default=Path(os.environ["LOCALAPPDATA"]) / "jaxe/save-identities")
    args = p.parse_args()
    print("Imported" if args.new_profile else "Available", import_save(args.archive, args.home, args.new_profile))
