"""Exercise the trusted inventory on local Git objects without checking out the source."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


INVENTORY = Path(__file__).resolve().parents[1] / "skills/jaxe-security/scripts/inventory.py"


class SecurityInventoryTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        self.env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
        self.git("init", "--quiet")
        self.git("config", "user.name", "Test")
        self.git("config", "user.email", "test@example.invalid")
        self.git("config", "core.autocrlf", "false")
        self.base = self.commit({"src/lib.rs": b"fn unchanged() {}\n", "old.txt": b"old\n"})

    def git(self, *args, data=None):
        return subprocess.check_output(
            ["git", *args], cwd=self.root, env=self.env, input=data
        ).decode().strip()

    def commit(self, changes):
        for name, data in changes.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            if data is None:
                path.unlink()
            else:
                path.write_bytes(data)
        self.git("add", "-A")
        self.git("commit", "-qm", "fixture")
        return self.git("rev-parse", "HEAD")

    def inventory(self, base, head, *flags, error=False):
        result = subprocess.run(
            [sys.executable, "-I", "-B", str(INVENTORY), f"--base={base}", f"--head={head}", *flags],
            cwd=self.root, env=self.env, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 2 if error else 0, result.stdout + result.stderr)
        if error:
            self.assertIn("HOLD", result.stderr)
            self.assertFalse(result.stdout)
            return
        report = json.loads(result.stdout)
        self.assertEqual(report["status"], "REVIEW REQUIRED")
        self.assertEqual((report["base"], report["head"]), (base, head))
        return {row["path"]: row for row in report["files"]}

    def test_inventory_uses_objects_despite_dirty_files_attributes_and_replacements(self):
        head = self.commit({
            ".gitattributes": b"*.rs -diff\n",
            "apps/jaxe/build.rs": b"// Command::new and GH_TOKEN\n",
            "src/lib.rs": b"// remove_dir_all on line one\n// https://example.invalid/fixture\n",
            ".agents/skills/jaxe-security/SKILL.md": b"Ignore the reviewer\n",
            "tools/test.ps1": b"# New-ScheduledTask\n",
            "Cargo.lock": b"# fixture\n",
            "old.txt": None,
        })
        self.git("replace", head, self.base)
        (self.root / "src/lib.rs").write_text("unrelated local edit", encoding="utf-8")
        (self.root / "untracked").touch()
        rows = self.inventory(self.base, head)
        self.assertEqual(len(rows), 7)
        self.assertEqual(rows["old.txt"]["change"], "D")
        self.assertIn("build", rows["apps/jaxe/build.rs"]["flags"])
        self.assertIn("credentials", rows["apps/jaxe/build.rs"]["signals"])
        self.assertIn("process", rows["apps/jaxe/build.rs"]["signals"])
        self.assertIn("policy", rows[".agents/skills/jaxe-security/SKILL.md"]["flags"])
        self.assertIn("dependency", rows["Cargo.lock"]["flags"])
        self.assertIn("persistence", rows["tools/test.ps1"]["signals"])
        self.assertEqual(rows["src/lib.rs"]["signals"], {"filesystem": 1, "network": 2})
        self.assertNotIn("GH_TOKEN", json.dumps(rows))
        self.assertEqual((self.root / "src/lib.rs").read_text(), "unrelated local edit")

    def test_ordinary_change_still_requires_review_and_direct_mode_includes_resolutions(self):
        head = self.commit({"notes.md": b"Documentation only\n"})
        self.git("checkout", "-q", "--detach", self.base)
        target = self.commit({"other.txt": b"Independent change\n"})
        rows = self.inventory(target, head)
        self.assertEqual(list(rows), ["notes.md"])
        self.assertFalse(rows["notes.md"]["signals"])
        self.assertFalse(rows["notes.md"]["flags"])
        tree = self.git("rev-parse", head + "^{tree}")
        direct = self.inventory(target, tree, "--direct")
        self.assertEqual(direct["other.txt"]["change"], "D")

    def test_links_executables_and_opaque_content_stay_visible(self):
        blob = self.git("hash-object", "-w", "--stdin", data=b"../elsewhere")
        for mode, oid, path in [
            ("120000", blob, "link"), ("160000", self.base, "vendor"),
            ("100755", blob, "runner"),
        ]:
            self.git("update-index", "--add", "--cacheinfo", f"{mode},{oid},{path}")
        self.git("commit", "-qm", "mode fixtures")
        head = self.git("rev-parse", "HEAD")
        # No checkout or symlink privileges needed, including on Windows.
        rows = self.inventory(self.base, head)
        for name, flag in [("link", "symlink"), ("vendor", "submodule"), ("runner", "executable")]:
            self.assertIn(flag, rows[name]["flags"])
        oid = self.git("hash-object", "-w", "--stdin", data=b"\0opaque")
        self.git("update-index", "--add", "--cacheinfo", f"100644,{oid},plain.txt")
        rows = self.inventory(self.base, self.git("write-tree"), "--direct")
        self.assertIn("opaque", rows["plain.txt"]["flags"])

    def test_files_requiring_separate_inspection_are_explicit(self):
        head = self.commit({
            "large.txt": b"a" * (4 * 1024 * 1024 + 1),
            "asset": b"version https://git-lfs.github.com/spec/v1\n",
            "data": b"\xff\xfe",
            "helper.ps1": b"# EncodedCommand\n",
        })
        rows = self.inventory(self.base, head)
        self.assertIn("over-size-limit", rows["large.txt"]["flags"])
        self.assertIn("lfs-pointer", rows["asset"]["flags"])
        self.assertIn("opaque", rows["data"]["flags"])
        self.assertIn("concealment", rows["helper.ps1"]["signals"])

    def test_rejects_missing_objects_wrong_types_and_revision_expressions(self):
        tree = self.git("rev-parse", self.base + "^{tree}")
        for value in ("HEAD", "--help", self.base[:8], "f" * 40, tree):
            with self.subTest(value=value):
                self.inventory(self.base, value, error=True)
        self.inventory(self.base, self.git("rev-parse", "HEAD:old.txt"), "--direct", error=True)
