#!/usr/bin/env python3
"""Score a hosted vision model on a test set. Sends the pictures to the host: use only ones with nothing personal in them.

cloud_bench.py TESTSET --model ID --key-file FILE [--host api.fireworks.ai] [--out FILE]
"""
import argparse, base64, http.client, io, json, re, statistics, time
from pathlib import Path

from PIL import Image

PROMPT = (
    "Find the control the user means in this screenshot of a Mac. "
    'Answer with JSON only: {"x": X, "y": Y}, its center on a 0-1000 scale of the picture\'s width and height, '
    'or {"x": null} if it is not visible.\nUser: '
)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("testset", type=Path)
    ap.add_argument("--model", required=True)
    ap.add_argument("--key-file", type=Path, required=True)
    ap.add_argument("--host", default="api.fireworks.ai")
    ap.add_argument("--out", type=Path)
    a = ap.parse_args()
    key = a.key_file.read_text().strip()
    link = http.client.HTTPSConnection(a.host, timeout=30)
    rows = []
    cases = json.loads((a.testset / "manifest.json").read_text())
    for n, c in enumerate([cases[0], *cases]):
        im = Image.open(a.testset / c["image"]).convert("RGB")
        im.thumbnail((1366, 1366), Image.LANCZOS)
        jpeg = io.BytesIO()
        im.save(jpeg, "JPEG", quality=85)
        body = {
            "model": a.model, "temperature": 0, "max_tokens": 40, "reasoning_effort": "none",
            "messages": [{"role": "user", "content": [
                {"type": "image_url", "image_url": {"url": "data:image/jpeg;base64," + base64.b64encode(jpeg.getvalue()).decode()}},
                {"type": "text", "text": PROMPT + c["request"]},
            ]}],
        }
        start = time.perf_counter()
        link.request("POST", "/inference/v1/chat/completions", json.dumps(body), {"Authorization": "Bearer " + key, "Content-Type": "application/json", "User-Agent": "bench"})
        reply = link.getresponse()
        out = json.loads(reply.read())
        ms = (time.perf_counter() - start) * 1000
        if n == 0:
            continue
        text = out["choices"][0]["message"].get("content") or "" if reply.status == 200 else json.dumps(out)[:200]
        xy = re.search(r'"x":\s*([\d.]+)\D+?([\d.]+)', text)
        w, h = c["size"]
        if xy:
            x, y = float(xy[1]) * w / 1000, float(xy[2]) * h / 1000
            b = c["box"]
            verdict = "wrong_point_on_absent" if b is None else "hit" if b[0] <= x <= b[2] and b[1] <= y <= b[3] else "wrong_point"
        else:
            verdict = "error" if "null" not in text else "correct_not_found" if c["box"] is None else "missed"
        rows.append({"image": c["image"], "request": c["request"], "answer": text, "verdict": verdict, "ms": round(ms)})
    counts = {}
    for r in rows:
        counts[r["verdict"]] = counts.get(r["verdict"], 0) + 1
    ms = sorted(r["ms"] for r in rows)
    summary = {"model": a.model.rsplit("/", 1)[-1], "testset": a.testset.name, "present": sum(c["box"] is not None for c in cases), "counts": counts, "ms_median": round(statistics.median(ms)), "ms_p95": ms[int(len(ms) * 0.95)]}
    print(json.dumps(summary))
    for r in rows:
        if r["verdict"] not in ("hit", "correct_not_found"):
            print("  ", r["verdict"], r["image"], r["request"], r["answer"])
    if a.out:
        a.out.write_text(json.dumps({"summary": summary, "rows": rows}, indent=1))


if __name__ == "__main__":
    main()
