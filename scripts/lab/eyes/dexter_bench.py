#!/usr/bin/env python3
"""Score Dexter-1 on a test set made by make_testset.py or a real-screenshot manifest.

Run from dexter/src/server: .venv/Scripts/python dexter_bench.py TESTSET... --device cuda:0 --out DIR

glance: one model pass from a centered cursor, scored on the pointer head.
reach:  the model's own control loop at 30 Hz against a still picture with a cursor drawn in,
        until it presses, says complete, says impossible, or 8 simulated seconds pass.
"""
import argparse, io, json, statistics, time
from pathlib import Path

from PIL import Image, ImageDraw

from dexter_model.episode import PixelSize, format_task_prompt
from dexter_server.runner import ModelRunner, download_model_dir
from dexter_server.session import ConnectionState, JpegFrame, Observation

HZ, CALL_EVERY, LIMIT_TICKS = 30, 4, 240
ARROW = [(0, 0), (0, 16), (4, 12), (7, 18), (9, 17), (6, 11), (11, 11)]
THRESHOLD = 0.6


def instruction(request):
    return ("Click " if request.startswith("the ") else "Click the control to ") + request


def picture(path, logical):
    return Image.open(path).convert("RGB").resize(logical, Image.LANCZOS)


def frame(image, x, y):
    im = image.copy()
    px, py = x * im.width, y * im.height
    ImageDraw.Draw(im).polygon([(px + a, py + b) for a, b in ARROW], (0, 0, 0), (255, 255, 255))
    buf = io.BytesIO()
    im.save(buf, "JPEG", quality=85)
    return JpegFrame.read(buf.getvalue())


def inside(case, x, y):
    if case["box"] is None:
        return False
    w, h = case["size"]
    x1, y1, x2, y2 = case["box"]
    return x1 <= x * w <= x2 and y1 <= y * h <= y2


def attempt(runner, image, prompt):
    state = ConnectionState(runner.checkpoint, prompt)
    state.begin("bench")
    row, planned, calls, first = [0.5, 0.5, 0.0, 0.0, 0.0], {}, [], None
    shown = frame(image, 0.5, 0.5)
    for tick in range(LIMIT_TICKS):
        if tick in planned:
            new = planned[tick]
            if new[2] >= 0.5 or new[3] >= 0.5:
                return first, calls, "press", (new[0], new[1]), tick
            if new[:2] != row[:2]:
                shown = frame(image, new[0], new[1])
            row = [new[0], new[1], 0.0, 0.0, new[4]]
        ask = tick % CALL_EVERY == 0
        state.observe(Observation("bench", shown, row, tick, tick / HZ, ask))
        if not ask:
            continue
        call = state.take_call()
        start = time.perf_counter()
        out = runner.run(call.fire)
        calls.append((time.perf_counter() - start) * 1000)
        first = first or (out.pointer_xy, out.task_status)
        for i, action in enumerate(out.actions.tolist()):
            planned[tick + runner.checkpoint.action_offset + i] = action
        if out.task_status[2] >= THRESHOLD:
            return first, calls, "impossible", None, tick
        if out.task_status[1] >= THRESHOLD:
            return first, calls, "complete", None, tick
    return first, calls, "timeout", None, LIMIT_TICKS


def verdict(case, end, point):
    if end == "press":
        return "wrong_press_on_absent" if case["box"] is None else "hit" if inside(case, *point) else "wrong_press"
    return "correct_refusal" if case["box"] is None else "missed"


def load(model_dir, device, sizes):
    if device != "mlx":
        return ModelRunner.load(model_dir, device, sizes)
    import mlx.core as mx
    from dexter_server.mlx_runner import MlxRunner
    return MlxRunner.load(model_dir, mx.float16, sizes)


def logical_size(case):
    return tuple(case.get("logical") or ((1440, 900) if case["size"][0] == 1440 else (1600, 1000)))


def bench(runner, testset, cases):
    rows = []
    for n, case in enumerate(cases):
        size = logical_size(case)
        image = picture(testset / case["image"], size)
        prompt = format_task_prompt(case.get("instruction") or instruction(case["request"]), "pc", *size)
        if n == 0:
            attempt(runner, image, prompt)
        (xy, status), calls, end, point, ticks = attempt(runner, image, prompt)
        rows.append({
            "image": case["image"], "request": case["request"], "present": case["box"] is not None,
            "glance_hit": inside(case, *xy), "glance_xy": [round(v, 4) for v in xy], "glance_status": [round(v, 3) for v in status],
            "end": end, "point": point, "reach_s": round(ticks / HZ, 2), "calls": len(calls),
            "call_ms": round(statistics.median(calls), 1), "verdict": verdict(case, end, point),
        })
        print(json.dumps(rows[-1]), flush=True)
    present = [r for r in rows if r["present"]]
    counts = {}
    for r in rows:
        counts[r["verdict"]] = counts.get(r["verdict"], 0) + 1
    hits = [r["reach_s"] for r in rows if r["verdict"] == "hit"]
    summary = {
        "n": len(rows), "present": len(present), "absent": len(rows) - len(present), "counts": counts,
        "glance_hits": sum(r["glance_hit"] for r in present),
        "call_ms_median": statistics.median(r["call_ms"] for r in rows), "call_ms_max": max(r["call_ms"] for r in rows),
        "reach_s_median": statistics.median(hits) if hits else None, "reach_s_max": max(hits, default=None),
    }
    return {"summary": summary, "rows": rows}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("testsets", type=Path, nargs="+")
    ap.add_argument("--device", default="cuda:0")
    ap.add_argument("--model", type=Path, help="local model folder instead of the Hugging Face download")
    ap.add_argument("--out", type=Path)
    a = ap.parse_args()
    a.out and a.out.mkdir(parents=True, exist_ok=True)
    sets = [(t, json.loads((t / "manifest.json").read_text())) for t in a.testsets]
    sizes = {logical_size(c) for _, cases in sets for c in cases}
    runner = load(a.model or download_model_dir(), a.device, tuple(PixelSize(*s) for s in sorted(sizes)))
    for testset, cases in sets:
        result = bench(runner, testset, cases)
        print(testset.name, json.dumps(result["summary"]), flush=True)
        if a.out:
            (a.out / f"dexter-{testset.name}.json").write_text(json.dumps(result, indent=1))


if __name__ == "__main__":
    main()
