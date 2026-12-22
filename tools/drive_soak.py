"""Compare RAM and VRAM at matching lap endpoints of a multi-lap Jaxe drive."""
import argparse
import csv
import json
from pathlib import Path
import re
from statistics import median


def measure(log, samples, limits=(128, 128)):
    if "DEATH/RESPAWN" in log:
        raise ValueError("Route interrupted by a respawn")
    markers = re.findall(r"lap (\d+) (start|end) unix=([\d.]+)", log)
    count = len(markers) // 2
    expected = [(str(i), event) for i in range(1, count + 1) for event in ("start", "end")]
    if count < 3 or [(i, event) for i, event, _ in markers] != expected:
        raise ValueError("Need at least three complete, consecutive laps")
    times = [int(row["unix_ms"]) for row in samples]
    if any(b <= a for a, b in zip(times, times[1:])):
        raise ValueError("Sample timestamps must be strictly increasing")
    rows = []
    for i in range(count):
        start, end = [round(float(s) * 1000) for _, _, s in markers[2*i:2*i+2]]
        if end <= start or i and start < rows[-1]["end"] - 1:
            raise ValueError("Invalid lap order")
        tail = [row for row in samples if max(start, end - 5000) < int(row["unix_ms"]) <= end]
        if len(tail) < 2 or end - int(tail[-1]["unix_ms"]) > 2000:
            raise ValueError(f"No usable endpoint for lap {i+1}")
        row = dict(lap=i+1, end=end)
        for key in ("ram_private_mb", "vram_used_mb"):
            values = [int(x[key]) for x in tail]
            if min(values) <= 0:
                raise ValueError(f"Missing memory reading for {key}")
            row[key] = median(values)
        rows.append(row)
    growth = {}
    for key, limit in zip(("ram_private_mb", "vram_used_mb"), limits):
        values = [r[key] for r in rows]
        rate = median((v - values[i]) / (j - i) for j, v in enumerate(values) for i in range(j))
        growth[key] = dict(delta=values[-1]-values[0], mib_per_lap=rate,
                           investigate=rate > 0 and values[-1]-values[0] > limit)
    return dict(laps=rows, growth=growth)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("drive", type=Path)
    p.add_argument("--ram", type=int, default=128, help="growth threshold in MiB")
    p.add_argument("--vram", type=int, default=128, help="growth threshold in MiB")
    args = p.parse_args()
    files = list((args.drive / "logs").glob("perf-*.csv"))
    if len(files) != 1 or (args.drive / "done.txt").read_text().strip() != "drive benchmark done":
        p.error("Expected one completed drive")
    with files[0].open(encoding="utf-8-sig", newline="") as stream:
        result = measure((args.drive / "tp-log.txt").read_text(encoding="utf-8-sig"),
                         list(csv.DictReader(stream)), (args.ram, args.vram))
    print(json.dumps(result, indent=2))
    raise SystemExit(int(any(v["investigate"] for v in result["growth"].values())))
