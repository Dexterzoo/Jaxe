"""Regression fixtures for the offline frame and save tools."""
import json
from pathlib import Path
import tempfile
import unittest
import zipfile

from gpu_replay import recurring
from xbox_save import ACCOUNT, TITLE, container_dir, import_save, manifest


class SaveArchive(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.home = self.root / "profiles"
        self.path = self.root / "export.zip"
        self.blob = dict(name="Save Game Data", size=5, path="containers/SARC0000/0")
        self.slot = dict(name="SARC0000", blobs=[self.blob])
        self.index = dict(titleId=TITLE, containers=[self.slot])

    def write(self, extra=None):
        with zipfile.ZipFile(self.path, "w") as archive:
            archive.writestr("export/container-index.json", json.dumps(self.index))
            archive.writestr("containers/SARC0000/0", b"saved")
            if extra:
                archive.writestr(extra, b"bad")

    def test_preview_then_import_preserves_other_profiles(self):
        self.write()
        self.assertEqual(import_save(self.path, self.home), ["SARC0000"])
        self.assertFalse(self.home.exists())
        self.home.mkdir()
        (self.home / "active.txt").write_text("default")
        import_save(self.path, self.home, "Transfer")
        profile, = self.home.glob("*/name.txt")
        folder = profile.parent / "data" / TITLE / "saves" / ACCOUNT / container_dir("SARC0000") / "v1"
        self.assertEqual((folder / "0").read_bytes(), b"saved")
        self.assertEqual((folder / "manifest").read_bytes(), manifest(["SARC0000", "SARC0000", "Save Game Data"]))
        with self.assertRaises(ValueError):
            import_save(self.path, self.home, "transfer")
        self.assertEqual((self.home / "active.txt").read_text(), "default")

    def test_rejects_bad_archive_before_publication(self):
        for extra in ("../escape", "z/../x", "z\\y", "CONTAINERS/SARC0000/0", "D:/a"):
            self.write(extra)
            if extra == "z\\y":
                # zipfile normalizes separators when writing on Windows.
                self.path.write_bytes(self.path.read_bytes().replace(b"z/y", b"z\\y"))
            with self.assertRaises(ValueError):
                import_save(self.path, self.home, "Import")
        for record, key, value in ((self.index, "titleId", 1), (self.blob, "size", 1),
                                   (self.slot, "blobs", [self.blob, self.blob]),
                                   (self.slot, "name", "../../escape")):
            old = record[key]
            record[key] = value
            self.write()
            with self.assertRaises(ValueError):
                import_save(self.path, self.home, "Import")
            record[key] = old
        self.assertFalse(self.home.exists())


class DrawSignatures(unittest.TestCase):
    def test_changed_program_or_instance_count_excludes_a_draw(self):
        def draw(index, program="a", instances=1):
            return dict(draw=index, indices=3, instances=instances, signature=dict(programs=[program]))

        a = dict(records=[draw(1), draw(2), draw(3, "b")])
        b = dict(records=[draw(7), draw(8, "b", 2)])
        c = dict(records=[draw(5), draw(6, "b")])
        self.assertEqual([x["draws"] for x in recurring([a, b, c])], [[[1, 2], [7], [5]]])
        self.assertFalse(recurring([a]))


if __name__ == "__main__":
    unittest.main()
