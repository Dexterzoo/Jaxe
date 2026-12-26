"""Break down a completed, single-lap detached camera flight by route leg.

Use complete telemetry rows, assigning each to the leg containing its midpoint.
Turn boundaries are approximate. Check foreground and clock coverage separately.
"""

import argparse
import bisect
import csv
import itertools
import math
import re
from datetime import datetime
from pathlib import Path
from statistics import median


def flight(log):
    required = (
        "viewport check pass",
        "detached=true camera mismatches=0",
        "fly deaths/respawns seen 0",
        "drive benchmark done",
    )
    if not all(token in log for token in required) or "DEATH/RESPAWN" in log:
        raise ValueError("Incomplete or unverified detached flight")
    markers = re.findall(r"lap (\d+) (start|end) unix=([\d.]+)([^\n]*)", log)
    if [(n, event) for n, event, *_ in markers] != [
        ("1", "start"),
        ("1", "end"),
    ] or "(finished)" not in markers[-1][3]:
        raise ValueError("Expected one finished lap")
    start, end = (float(m[2]) for m in markers)
    routes = re.findall(r"fly ([-0-9. ]+) speed=([0-9.]+) up=[-0-9.]+ laps=1 loop", log)
    if len(routes) != 1:
        raise ValueError("Expected one constant-speed loop")
    coords, speed = routes[0]
    values = list(map(float, coords.split()))
    speed = float(speed)
    if len(values) != 18 or speed <= 0 or not math.isfinite(speed):
        raise ValueError("Expected six waypoints and positive speed")
    points = [values[i : i + 3] for i in range(0, len(values), 3)]
    seconds = [
        math.dist(a, b) / speed for a, b in itertools.pairwise(points + points[:1])
    ]
    edges = list(itertools.accumulate(seconds, initial=0))
    if (
        not all(math.isfinite(x) and x > 0 for x in seconds)
        or not math.isfinite(end - start)
        or end - start <= edges[-2]
        or abs(edges[-1] - (end - start)) > 0.5
    ):
        raise ValueError("Elapsed time does not match route")
    edges[-1] = end - start
    return start, end, edges


def read_rows(path):
    with path.open(encoding="utf-8-sig", newline="") as stream:
        return list(csv.DictReader(stream))


def split_rows(rows, start, end, edges):
    times = [int(row["unix_ms"]) / 1000 for row in rows]
    if (
        not times
        or times[0] > start
        or times[-1] < end
        or any(t <= s for s, t in itertools.pairwise(times))
    ):
        raise ValueError("Telemetry must span the lap with increasing timestamps")
    groups = [[] for _ in edges[1:]]
    for i, (left, right) in enumerate(itertools.pairwise(times), 1):
        if left < start or right > end:
            continue
        samples = list(map(int, rows[i]["present_us"].split()))
        if (
            not samples
            or min(samples) <= 0
            or abs(sum(samples) / 1e6 - (right - left)) > 0.125
        ):
            raise ValueError(f"Incomplete frame times in telemetry row {i}")
        leg = bisect.bisect_right(edges, (left + right) / 2 - start) - 1
        groups[leg].append((i, samples))
    if not all(groups):
        raise ValueError("A leg has no complete telemetry rows")
    return groups


def summarize(leg, left, right, group, rows, logged, foreground):
    samples = sorted(value for _, values in group for value in values)
    duration = sum(samples) / 1e6
    entry = {
        "leg": leg,
        "start_s": round(left, 3),
        "end_s": round(right, 3),
        "bins": len(group),
        "frames": len(samples),
        "duration_s": round(duration, 4),
        "fps": round(len(samples) / duration, 2),
    }
    for q in (50, 95, 99, 99.9, 100):
        entry[f"p{q}_ms"] = samples[math.ceil(len(samples) * (q / 100)) - 1] / 1000
    for threshold in (50, 100, 500):
        entry[f"ge{threshold}"] = sum(v >= threshold * 1000 for v in samples)
    entry["ge100_per_min"] = round(entry["ge100"] * 60 / duration, 1)

    def field(name):
        return [float(rows[i][name]) for i, _ in group]

    for name in (
        "draws",
        "dropped",
        "preparing_ms",
        "gpu_wait_ms",
        "vram_used_mb",
        "shared_used_mb",
    ):
        entry["median_" + name] = round(median(field(name)), 3)
    entry["minimum_headroom_mib"] = min(
        b - a for a, b in zip(field("vram_used_mb"), field("vram_budget_mb"))
    )
    entry["misses"] = sum(
        int(rows[i]["shader_cache_misses"]) - int(rows[i - 1]["shader_cache_misses"])
        for i, _ in group
    )
    entry["focus_samples"] = len(foreground)
    entry["focused"] = sum(foreground)
    entry["noted_reports"] = len(logged)
    for i, name in enumerate(("calls", "own_streams", "submit_helper_ms"), 1):
        entry["median_" + name] = (
            round(median(o[i] for o in logged), 3) if logged else None
        )
    return entry


def analyze(root):
    start, end, edges = flight((root / "tp-log.txt").read_text(encoding="utf-8-sig"))
    paths = list((root / "logs").glob("perf-*.csv"))
    if len(paths) != 1:
        raise ValueError("Expected exactly one logs/perf-*.csv file")
    rows = read_rows(paths[0])
    groups = split_rows(rows, start, end, edges)
    report = re.compile(
        r"^([\d:T.\-]+Z) .*?noted lists \(JAXE_NOTED_LISTS\), a frame: "
        r"(\d+) calls written down and made, ([\d.]+) streams made by "
        r"the submitting thread, ([\d.]+) ms in submissions"
    )
    notes = []
    with (root / "logs" / "engine.log").open(
        encoding="utf-8-sig", errors="replace"
    ) as log:
        for line in log:
            if match := report.match(line):
                stamp, calls, own, ms = match.groups()
                notes.append(
                    (
                        datetime.fromisoformat(stamp).timestamp(),
                        float(calls),
                        float(own),
                        float(ms),
                    )
                )
    focus = [
        (float(row["unix"]), int(row["active"]))
        for row in read_rows(root / "foreground.csv")
    ]

    def result(label, left, right, group):
        logged = [o for o in notes if start + left <= o[0] < start + right]
        foreground = [a for t, a in focus if start + left <= t < start + right]
        return summarize(label, left, right, group, rows, logged, foreground)

    out = [
        result(i + 1, edges[i], edges[i + 1], group) for i, group in enumerate(groups)
    ]
    out.append(
        result("interior", 0, edges[-1], list(itertools.chain.from_iterable(groups)))
    )
    return out


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path)
    parser.add_argument("output", type=Path, help="New CSV path")
    args = parser.parse_args()
    try:
        results = analyze(args.capture)
        with args.output.open("x", newline="", encoding="utf-8") as stream:
            writer = csv.DictWriter(stream, fieldnames=results[0])
            writer.writeheader()
            writer.writerows(results)
    except (OSError, ValueError, TypeError, KeyError, csv.Error) as error:
        parser.error(str(error))
