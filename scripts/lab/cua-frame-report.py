#!/usr/bin/env python3
"""Summarize driver phase timings from a profiled sampled cold-start run."""
import argparse
from collections import defaultdict
from pathlib import Path
from statistics import median


def read_turns(path):
    turns = {}
    for line in path.read_text().splitlines():
        tag, pid, stage, micros = line.split()
        if tag != "CUAFRAME":
            raise ValueError(f"Unexpected trace record {tag}")
        if stage == "begin":
            turns.setdefault(pid, []).append({})
        turn = turns[pid][-1]
        if stage in turn:
            raise ValueError(f"Repeated {stage} for process {pid}. Inspect retries in the raw trace")
        turn[stage] = int(micros) / 1000
    return list(turns.values())


def report(log, trace, driver):
    samples = [row.split()[1] for row in log.read_text().splitlines()
               if row.startswith("COLDPAIR ") and row.split()[2] == driver]
    runs = read_turns(trace)
    if not runs or len(samples) != len(runs):
        raise ValueError(f"{len(samples)} sampled pairs but {len(runs)} traced processes")
    groups = defaultdict(list)
    for app, turns in zip(samples, runs):
        if len(turns) != 2:
            raise ValueError(f"Expected cold and warm reads, saw {len(turns)}")
        for phase, t in zip(("cold", "warm"), turns):
            groups[app, phase].append(t)
    spans = [("discover", "begin", "discovered"), ("prepare", "discovered", "invoke"),
             ("preflight", "invoke", "fork"), ("raw", "raw", "pixels"),
             ("encode+verify", "pixels", "encoded"), ("AX init", "ax", "ax_ready"),
             ("AX walk", "ax_ready", "walked"), ("both", "fork", "joined"),
             ("finish", "joined", "verified")]
    for (app, phase), rows in groups.items():
        print(f"{app} {phase} n={len(rows)}   medians in ms (image and AX overlap)")
        for label, start, end in spans:
            values = [row[end] - row[start] for row in rows]
            print(f"  {label:15s} {median(values):6.2f}")
        print(f"  backing frames {sum('backing' in t for t in rows)}/{len(rows)}")
        sck = [t["sck_done"]-t["sck"] for t in rows if "sck_done" in t]
        if sck:
            print(f"  SCK image {median(sck):.2f} ms across {len(sck)} captures")
        print(f"  AX last in {sum(t['walked'] > t['encoded'] for t in rows)}/{len(rows)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("trace", type=Path)
    parser.add_argument("--driver", choices=["sampled", "backing"], default="sampled")
    args = parser.parse_args()
    report(args.log, args.trace, args.driver)
