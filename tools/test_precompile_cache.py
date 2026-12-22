"""Check offline shader preparation with a packaged engine and recorded pipelines."""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path)
    parser.add_argument("pipelines", type=Path, help="directory containing created-*.bin")
    args = parser.parse_args()
    engine = args.engine.resolve(strict=True)
    with tempfile.TemporaryDirectory() as work:
        cache = Path(work) / "cache"
        (cache / "pipelines").mkdir(parents=True)
        for name in ("created-pipelines.bin", "created-shaders.bin"):
            shutil.copyfile(args.pipelines / name, cache / "pipelines" / name)
        env = {k: v for k, v in os.environ.items() if not k.startswith("JAXE_")}
        env.update(JAXE_CACHE_DIR=str(cache), JAXE_DATA_DIR=str(Path(work) / "data"),
                   JAXE_PRELOAD_THREADS="24")

        def run(command, **settings):
            output = subprocess.check_output([engine, command], cwd=work, env=env | settings,
                                             text=True, encoding="utf-8", errors="replace")
            print(output.strip())
            return output

        run("precompile")
        shaders = cache / "shaders"
        snapshot = shaders / "translations-v1.pack"
        original = snapshot.stat()
        if original.st_size <= 8:
            raise RuntimeError("The fixture produced no packed translations")

        # Leave only the snapshot so individual files cannot mask a broken reader.
        loose = shaders.rename(cache / "loose")
        shaders.mkdir()
        (loose / snapshot.name).rename(snapshot)
        warm = run("precompile", JAXE_SHADER_AUDIT="1")
        if not re.search(r"Compared [1-9]\d* cached translations, 0 mismatches", warm):
            raise RuntimeError("Warm precompile did not reuse the prepared shaders")
        if any(shaders.glob("??/*")):
            raise RuntimeError("Warm precompile had to recreate individual translations")
        if not os.path.samestat(original, snapshot.stat()):
            raise RuntimeError("Warm precompile replaced the snapshot after finishing pipelines")

        run("pack-shaders")
        if os.path.samestat(original, snapshot.stat()):
            raise RuntimeError("Explicit pack-shaders did not rebuild the snapshot")


if __name__ == "__main__":
    main()
