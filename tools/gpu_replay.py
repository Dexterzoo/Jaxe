"""Replay a local RenderDoc frame, compare draw outputs, or inspect a pixel.

Use python tools/gpu_replay.py --help. Captures and output are private.
"""
import json
import os
import sys
import traceback


def draws(rd, actions):
    for action in actions:
        if action.children:
            yield from draws(rd, action.children)
        elif action.flags & (rd.ActionFlags.Drawcall | rd.ActionFlags.MeshDispatch):
            yield action


def modification(value):
    if not value.IsValid():
        return None
    return dict(rgba=list(value.col.floatValue), depth=value.depth, stencil=value.stencil)


def history(rd, controller, texture, x, y):
    edits = controller.PixelHistory(texture, x, y, rd.Subresource(), rd.CompType.Typeless)
    tests = ("backfaceCulled", "depthBoundsFailed", "depthClipped", "depthTestFailed",
             "predicationSkipped", "sampleMasked", "scissorClipped", "shaderDiscarded",
             "stencilTestFailed", "viewClipped", "unboundPS")
    return [dict(event=e.eventId, primitive=e.primitiveID, fragment=e.fragIndex,
                 passed=e.Passed(), rejected=[t for t in tests if getattr(e, t)],
                 before=modification(e.preMod), shader=modification(e.shaderOut),
                 after=modification(e.postMod)) for e in edits]


def replay(rd, path, job):
    import hashlib
    cap = rd.OpenCaptureFile()
    controller = None
    try:
        status = cap.OpenFile(path, "", None)
        if status != rd.ResultCode.Succeeded:
            raise RuntimeError(str(status))
        status, controller = cap.OpenCapture(rd.ReplayOptions(), None)
        if status != rd.ResultCode.Succeeded:
            raise RuntimeError(str(status))
        textures = {t.resourceId: t for t in controller.GetTextures()}
        actions = list(draws(rd, controller.GetRootActions()))
        if not actions:
            raise RuntimeError("Capture contains no graphics draws")
        first = job["first"]
        end = job["last"] or len(actions)
        records = []
        last_texture = None
        for index, action in enumerate(actions[first-1:end], first):
            controller.SetFrameEvent(action.eventId, True)
            targets = list(action.outputs) + [action.depthOut]
            outputs = []
            for slot, resource in enumerate(targets):
                if resource == rd.ResourceId.Null():
                    continue
                t = textures[resource]
                data = controller.GetTextureData(resource, rd.Subresource())
                if not data:
                    raise RuntimeError("Unreadable target at event {}".format(action.eventId))
                outputs.append(dict(slot=slot, width=t.width, height=t.height,
                                    format=t.format.Name(), digest=hashlib.sha256(bytes(data)).hexdigest()))
            state = controller.GetPipelineState()
            programs = []
            for stage in (rd.ShaderStage.Vertex, rd.ShaderStage.Pixel, rd.ShaderStage.Geometry,
                          rd.ShaderStage.Hull, rd.ShaderStage.Domain, rd.ShaderStage.Mesh):
                shader = state.GetShaderReflection(stage)
                if shader is not None:
                    code = bytes(shader.rawBytes)
                    programs.append([str(stage), hashlib.sha256(code).hexdigest() if code else str(shader.resourceId)])
            buffers = [[str(v.resourceId), v.byteOffset, v.byteStride] for v in state.GetVBuffers()
                       if v.resourceId != rd.ResourceId.Null()]
            ib = state.GetIBuffer()
            signature = dict(programs=programs, vertex=buffers, index=[str(ib.resourceId), ib.byteOffset],
                             first_index=action.indexOffset, vertex_offset=action.vertexOffset,
                             base_vertex=action.baseVertex, first_instance=action.instanceOffset,
                             topology=str(state.GetPrimitiveTopology()))
            records.append(dict(draw=index, event=action.eventId, signature=signature, indices=action.numIndices,
                                indexed=bool(action.flags & rd.ActionFlags.Indexed),
                                instances=action.numInstances, targets=outputs))
            last_texture = targets[job["slot"]]
        if not records or not any(r["targets"] for r in records):
            raise RuntimeError("No readable output for selected draws")
        result = dict(draw_count=len(actions), records=records)
        if job["pixel"] is not None:
            x, y = job["pixel"]
            tex = textures.get(last_texture)
            if not tex or not (0 <= x < tex.width and 0 <= y < tex.height):
                raise ValueError("Pixel outside selected target or slot unbound")
            result["pixel"] = dict(x=x, y=y, slot=job["slot"], event=records[-1]["event"],
                                   changes=history(rd, controller, last_texture, x, y))
        return result
    finally:
        if controller is not None:
            controller.Shutdown()
        cap.Shutdown()


def difference(a, b):
    """Align by draw ordinal. API event IDs may shift with extra markers."""
    import itertools
    for left, right in itertools.zip_longest(a["records"], b["records"]):
        if not left or not right:
            return dict(draw=(left or right)["draw"], reason="missing draw")
        for field in ("indices", "instances", "targets"):
            if left[field] != right[field]:
                return dict(draw=left["draw"], event_a=left["event"], event_b=right["event"],
                            reason=field)
    return None


def recurring(frames):
    """Report matching draw signatures shared by all captures as candidates only."""
    from collections import defaultdict
    tables = []
    for frame in frames:
        table = defaultdict(list)
        for row in frame["records"]:
            sig = row.get("signature")
            if sig and sig.get("programs"):
                key = json.dumps([sig, row["indices"], row["instances"]], sort_keys=True)
                table[key].append(row["draw"])
        tables.append(table)
    return [dict(draws=[table[key] for table in tables], signature=json.loads(key))
            for key in sorted(set.intersection(*(set(table) for table in tables)))] if len(tables) > 1 else []


def recurring_sequences(frames, width=3):
    """Match adjacent indexed calls. A changed binding breaks the sequence."""
    from collections import defaultdict
    if len(frames) < 2 or width < 2:
        return []
    tables = []
    for frame in frames:
        table = defaultdict(list)
        window = []
        last_draw = None
        for row in frame["records"]:
            sig = row.get("signature", {})
            if last_draw is not None and row["draw"] != last_draw + 1:
                window.clear()
            last_draw = row["draw"]
            if not row.get("indexed") or not sig.get("programs") or not sig.get("index"):
                window.clear()
                continue
            window.append([sig, row["indices"], row["instances"]])
            window = window[-width:]
            if len(window) == width:
                table[json.dumps(window, sort_keys=True)].append(row["draw"] - width + 1)
        tables.append(table)
    return [dict(first_draws=[t[k] for t in tables], count=width, commands=json.loads(k))
            for k in sorted(set.intersection(*(set(t) for t in tables)))]


def worker():
    job = json.loads(os.environ["JAXE_REPLAY_JOB"])
    try:
        import renderdoc as rd
        result = dict(a=replay(rd, job["capture"], job))
        if job["other"]:
            result["b"] = replay(rd, job["other"], job)
            frames = [result["a"], result["b"]] + [replay(rd, path, job) for path in job["more"]]
            result["recurring_candidates"] = recurring(frames)
            result["recurring_sequences"] = recurring_sequences(frames)
            result["first_difference"] = difference(result["a"], result["b"])
    except Exception:
        result = dict(error=traceback.format_exc())
    with open(job["result"], "w", encoding="utf-8") as out:
        json.dump(result, out, indent=2)
    raise SystemExit(0)


def main():
    import argparse
    import subprocess
    import tempfile
    from pathlib import Path
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("capture", type=Path)
    p.add_argument("--other", type=Path)
    p.add_argument("--more", nargs="+", type=Path, default=[], help="Additional captures for the draw census")
    p.add_argument("--renderdoc", default="qrenderdoc.exe")
    p.add_argument("--first", type=int, default=1, help="first draw, one-based")
    p.add_argument("--last", type=int, help="last draw inclusive")
    p.add_argument("--pixel", type=int, nargs=2, metavar=("X", "Y"))
    p.add_argument("--slot", type=int, choices=range(9), default=0, help="color 0-7 or depth 8")
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    if args.first < 1 or (args.last is not None and args.last < args.first):
        p.error("invalid draw range")
    if args.more and not args.other:
        p.error("--more requires --other")
    if args.output.exists():
        p.error("choose a new output file")
    with tempfile.TemporaryDirectory() as tmp:
        result = Path(tmp) / "report.json"
        job = dict(capture=str(args.capture.resolve(strict=True)), first=args.first, last=args.last,
                   other=str(args.other.resolve(strict=True)) if args.other else None,
                   pixel=args.pixel, slot=args.slot, result=str(result),
                   more=[str(p.resolve(strict=True)) for p in args.more])
        subprocess.run([args.renderdoc, "--python", str(Path(__file__).resolve())],
                       env=dict(os.environ, JAXE_REPLAY_JOB=json.dumps(job)), check=True)
        if not result.is_file():
            raise SystemExit("RenderDoc produced no report")
        data = json.loads(result.read_text(encoding="utf-8"))
        if "error" in data:
            raise SystemExit(data["error"])
        with args.output.open("x", encoding="utf-8") as out:
            json.dump(data, out, indent=2)
        print("Replayed", len(data["a"]["records"]), "draws")
        if args.other:
            print("First difference", data["first_difference"])
        if args.pixel:
            print("Pixel modifications", len(data["a"]["pixel"]["changes"]))


if "pyrenderdoc" in globals() and os.environ.get("JAXE_REPLAY_JOB"):
    worker()
elif __name__ == "__main__":
    main()
