#!/usr/bin/env python3
"""Call a llama-server once per test case and score the answers.

bench.py TESTSET --task click|box [--max-width N] [--url U] [--out FILE]
Standard library only, unless --max-width needs Pillow to downscale.
"""
import argparse, base64, io, json, statistics, time, urllib.request
from pathlib import Path

INT = {"type": "integer", "minimum": 0, "maximum": 1000}
ANSWER = {
    "click": {"type": "object", "properties": {"x": INT, "y": INT}, "required": ["x", "y"]},
    "box": {"type": "object", "properties": {"box": {"type": "array", "items": INT, "minItems": 4, "maxItems": 4}}, "required": ["box"]},
}
NOT_FOUND = {"type": "object", "properties": {"not_found": {"const": True}}, "required": ["not_found"]}
LEAD = {"click": "output a click position.", "box": "output its bounding box."}
# The model card's training prompt, character for character.
FULL = {
    "click": {"properties": {"x": {"description": "X coordinate as integer in [0, 1000]", "maximum": 1000, "minimum": 0, "title": "X", "type": "integer"}, "y": {"description": "Y coordinate as integer in [0, 1000]", "maximum": 1000, "minimum": 0, "title": "Y", "type": "integer"}}, "required": ["x", "y"], "title": "VisualLocalizerOutput", "type": "object"},
    "box": {"properties": {"box": {"description": "Bounding box [x1, y1, x2, y2] as integers in [0, 1000]", "items": {"maximum": 1000, "minimum": 0, "type": "integer"}, "maxItems": 4, "minItems": 4, "title": "Box", "type": "array"}}, "required": ["box"], "title": "VisualBoxOutput", "type": "object"},
}
FULL_NOT_FOUND = {"properties": {"not_found": {"const": True, "title": "Not Found", "type": "boolean"}}, "required": ["not_found"], "title": "NotFound", "type": "object"}


def prompt(target, task):
    schema = {"anyOf": [FULL[task], FULL_NOT_FOUND]}
    return (
        "Localize an element on the GUI image according to the provided target and " + LEAD[task] + "\n"
        f" * You must output a valid JSON following the format: {schema}\n"
        ' * If the target is not visible on the screen, output {"not_found": true} instead.\n'
        f" Your target is:\n{target}"
    )


def load(path, max_width):
    data = path.read_bytes()
    if max_width:
        from PIL import Image
        im = Image.open(io.BytesIO(data))
        if im.width > max_width:
            im = im.resize((max_width, round(im.height * max_width / im.width)), Image.LANCZOS)
            buf = io.BytesIO()
            im.save(buf, "PNG")
            data = buf.getvalue()
    return data


def call(url, image, target, task):
    start = time.perf_counter()
    body = {
        "messages": [{"role": "user", "content": [
            {"type": "image_url", "image_url": {"url": "data:image/png;base64," + base64.b64encode(image).decode()}},
            {"type": "text", "text": prompt(target, task)},
        ]}],
        "temperature": 0, "max_tokens": 128, "cache_prompt": False,
        "chat_template_kwargs": {"enable_thinking": False},
        "response_format": {"type": "json_schema", "json_schema": {"schema": {"anyOf": [ANSWER[task], NOT_FOUND]}}},
    }
    req = urllib.request.Request(url + "/v1/chat/completions", json.dumps(body).encode(), {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=60) as res:
        out = json.load(res)
    return (time.perf_counter() - start) * 1000, out


def score(answer, case, task):
    if answer.get("not_found"):
        return ("correct_not_found" if case["box"] is None else "missed_not_found"), None
    w, h = case["size"]
    if task == "click":
        x, y = answer["x"], answer["y"]
    else:
        x, y = (answer["box"][0] + answer["box"][2]) / 2, (answer["box"][1] + answer["box"][3]) / 2
    point = (round(x * w / 1000), round(y * h / 1000))
    if case["box"] is None:
        return "wrong_point_on_absent", point
    x1, y1, x2, y2 = case["box"]
    return ("hit" if x1 <= point[0] <= x2 and y1 <= point[1] <= y2 else "wrong_point"), point


def spread(values):
    v = sorted(values)
    return {"median": round(statistics.median(v)), "p95": round(v[max(0, -(-95 * len(v) // 100) - 1)]), "max": round(v[-1])}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("testset", type=Path)
    ap.add_argument("--task", choices=["click", "box"], default="click")
    ap.add_argument("--max-width", type=int)
    ap.add_argument("--url", default="http://127.0.0.1:18080")
    ap.add_argument("--out", type=Path)
    a = ap.parse_args()
    cases = json.loads((a.testset / "manifest.json").read_text())
    images = [load(a.testset / c["image"], a.max_width) for c in cases]
    call(a.url, images[0], cases[0]["request"], a.task)
    rows = []
    for case, image in zip(cases, images):
        ms, out = call(a.url, image, case["request"], a.task)
        text = out["choices"][0]["message"]["content"]
        verdict, point = score(json.loads(text), case, a.task)
        t = out.get("timings", {})
        rows.append({"image": case["image"], "request": case["request"], "size": case["size"], "bytes": len(image), "total_ms": round(ms, 1),
                     "server_ms": round(t.get("prompt_ms", 0) + t.get("predicted_ms", 0), 1), "prompt_tokens": t.get("prompt_n"),
                     "answer": text, "point": point, "box": case["box"], "verdict": verdict})
    counts = {}
    for r in rows:
        counts[r["verdict"]] = counts.get(r["verdict"], 0) + 1
    summary = {"task": a.task, "max_width": a.max_width, "n": len(rows), "total_ms": spread([r["total_ms"] for r in rows]),
               "server_ms": spread([r["server_ms"] for r in rows]), "counts": counts}
    for width in sorted({r["size"][0] for r in rows}):
        sub = [r for r in rows if r["size"][0] == width]
        summary[f"w{width}"] = {"total_ms": spread([r["total_ms"] for r in sub]), "hits": sum(r["verdict"] == "hit" for r in sub), "present": sum(r["box"] is not None for r in sub)}
    print(json.dumps(summary))
    for r in rows:
        if r["verdict"] not in ("hit", "correct_not_found"):
            print(f'  {r["verdict"]:22} {r["image"]:18} {r["request"]!r} {r["answer"]}')
    if a.out:
        a.out.write_text(json.dumps({"summary": summary, "rows": rows}, indent=1))


if __name__ == "__main__":
    main()
