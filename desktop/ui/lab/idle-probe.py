#!/usr/bin/env python3
"""Port of scripts/lab/idle-probe.sh for Windows and Linux.

Samples Perry's whole process tree (the app and its webview processes) once a second.
CPU is the tree's CPU time over wall time, as a percentage of one core. Memory is the
tree's private working set (plan section 8, decision 10): on Linux the sum of
Private_Clean and Private_Dirty from /proc/<pid>/smaps_rollup, on Windows the sum of
PROCESS_MEMORY_COUNTERS_EX2.PrivateWorkingSetSize. Also reports summed RSS for comparison.

Usage: idle-probe.py --pid <pid> [--seconds 60] [--csv out.csv] [--json]
Budgets: average CPU <= 0.5 %, maximum private working set <= 180 MB.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from pathlib import Path

CPU_BUDGET = 0.5
MEMORY_BUDGET_MB = 180.0


def linux_children() -> dict[int, list[int]]:
    children: dict[int, list[int]] = {}
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            fields = (entry / "stat").read_text().rsplit(")", 1)[1].split()
        except OSError:
            continue
        children.setdefault(int(fields[1]), []).append(int(entry.name))
    return children


Sample = dict[int, tuple[str, float, int, int]]


def linux_sample(root: int) -> Sample:
    tree, children = [root], linux_children()
    for pid in tree:
        tree.extend(children.get(pid, []))
    hz = os.sysconf("SC_CLK_TCK")
    found: Sample = {}
    for pid in tree:
        try:
            stat = Path(f"/proc/{pid}/stat").read_text()
            fields = stat.rsplit(")", 1)[1].split()
            private = rss = 0
            for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
                name, _, value = line.partition(":")
                if name in ("Private_Clean", "Private_Dirty"):
                    private += int(value.split()[0]) * 1024
                elif name == "Rss":
                    rss += int(value.split()[0]) * 1024
            found[pid] = (stat.split("(", 1)[1].rsplit(")", 1)[0], (int(fields[11]) + int(fields[12])) / hz, private, rss)
        except (OSError, IndexError, ValueError):
            continue
    return found


def windows_sample(root: int) -> Sample:
    import ctypes
    from ctypes import wintypes

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    psapi = ctypes.WinDLL("psapi", use_last_error=True)

    class Entry(ctypes.Structure):
        _fields_ = [("dwSize", wintypes.DWORD), ("cntUsage", wintypes.DWORD), ("th32ProcessID", wintypes.DWORD),
                    ("th32DefaultHeapID", ctypes.c_void_p), ("th32ModuleID", wintypes.DWORD), ("cntThreads", wintypes.DWORD),
                    ("th32ParentProcessID", wintypes.DWORD), ("pcPriClassBase", ctypes.c_long), ("dwFlags", wintypes.DWORD),
                    ("szExeFile", ctypes.c_char * 260)]

    class Counters(ctypes.Structure):
        _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD)] + [
            (name, ctypes.c_size_t) for name in ("PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage", "QuotaPagedPoolUsage",
                                                 "QuotaPeakNonPagedPoolUsage", "QuotaNonPagedPoolUsage", "PagefileUsage", "PeakPagefileUsage",
                                                 "PrivateUsage", "PrivateWorkingSetSize", "SharedCommitUsage")]

    snapshot = kernel32.CreateToolhelp32Snapshot(0x2, 0)
    entry = Entry()
    entry.dwSize = ctypes.sizeof(Entry)
    children: dict[int, list[int]] = {}
    names: dict[int, str] = {}
    ok = kernel32.Process32First(snapshot, ctypes.byref(entry))
    while ok:
        children.setdefault(entry.th32ParentProcessID, []).append(entry.th32ProcessID)
        names[entry.th32ProcessID] = entry.szExeFile.decode(errors="replace")
        ok = kernel32.Process32Next(snapshot, ctypes.byref(entry))
    kernel32.CloseHandle(snapshot)
    tree = [root]
    for pid in tree:
        tree.extend(children.get(pid, []))
    found: Sample = {}
    for pid in tree:
        handle = kernel32.OpenProcess(0x1000 | 0x0400, False, pid)
        if not handle:
            continue
        seconds = 0.0
        private = rss = 0
        created, exited, kernel, user = (wintypes.FILETIME() for _ in range(4))
        if kernel32.GetProcessTimes(handle, ctypes.byref(created), ctypes.byref(exited), ctypes.byref(kernel), ctypes.byref(user)):
            for time_value in (kernel, user):
                seconds += ((time_value.dwHighDateTime << 32) | time_value.dwLowDateTime) / 1e7
        counters = Counters()
        counters.cb = ctypes.sizeof(Counters)
        if psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
            private += counters.PrivateWorkingSetSize
            rss += counters.WorkingSetSize
        kernel32.CloseHandle(handle)
        found[pid] = (names.get(pid, "?"), seconds, private, rss)
    return found


def alive(pid: int) -> bool:
    if sys.platform == "win32":
        import ctypes
        handle = ctypes.windll.kernel32.OpenProcess(0x1000, False, pid)
        if handle:
            ctypes.windll.kernel32.CloseHandle(handle)
        return bool(handle)
    return Path(f"/proc/{pid}").exists()


def process_kind(pid: int) -> str:
    if sys.platform != "win32":
        return ""
    import subprocess
    line = subprocess.run(["powershell.exe", "-NoProfile", "-Command", f"(Get-CimInstance Win32_Process -Filter 'ProcessId = {pid}').CommandLine"],
                          capture_output=True, text=True).stdout
    for part in line.split():
        if part.startswith("--type="):
            kind = part[7:]
            for extra in line.split():
                if extra.startswith("--utility-sub-type="):
                    kind += ":" + extra.split("=", 1)[1].split(".")[-1]
            return f" ({kind})"
    return " (browser)" if "msedgewebview2" in line else ""


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--pid", type=int, required=True)
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--csv", type=Path)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    sample = windows_sample if sys.platform == "win32" else linux_sample
    if not alive(args.pid):
        print(f"idle-probe: no process {args.pid}", file=sys.stderr)
        return 2
    rows = []
    peaks: dict[int, float] = {}
    first = sample(args.pid)
    previous = first
    cpu_before = sum(entry[1] for entry in first.values())
    wall_before = start = time.monotonic()
    for index in range(args.seconds):
        time.sleep(1)
        if not alive(args.pid):
            print(f"idle-probe: Perry (pid {args.pid}) exited mid-probe", file=sys.stderr)
            return 2
        last = sample(args.pid)
        cpu = sum(entry[1] for entry in last.values())
        wall = time.monotonic()
        for pid, entry in last.items():
            if pid in previous:
                peaks[pid] = max(peaks.get(pid, 0.0), (entry[1] - previous[pid][1]) / (wall - wall_before) * 100)
        previous = last
        rows.append({"sample": index, "cpu_percent": max(cpu - cpu_before, 0) / (wall - wall_before) * 100,
                     "private_mb": sum(entry[2] for entry in last.values()) / 2**20,
                     "rss_mb": sum(entry[3] for entry in last.values()) / 2**20, "processes": len(last)})
        cpu_before, wall_before = cpu, wall
    if args.csv:
        args.csv.parent.mkdir(parents=True, exist_ok=True)
        with args.csv.open("w") as out:
            out.write("sample,cpu_percent,private_mb,rss_mb,processes\n")
            for row in rows:
                out.write(f"{row['sample']},{row['cpu_percent']:.4f},{row['private_mb']:.1f},{row['rss_mb']:.1f},{row['processes']}\n")
    average = sum(row["cpu_percent"] for row in rows) / len(rows)
    result = {
        "samples": len(rows),
        "avg_cpu_percent": round(average, 3),
        "max_cpu_percent": round(max(row["cpu_percent"] for row in rows), 3),
        "max_private_mb": round(max(row["private_mb"] for row in rows), 1),
        "max_rss_mb": round(max(row["rss_mb"] for row in rows), 1),
        "processes": rows[-1]["processes"],
        "by_process": {f"{name} {pid}{process_kind(pid)}": {"avg_cpu_percent": round((seconds - first.get(pid, (name, seconds))[1]) / (wall - start) * 100, 3),
                                         "max_cpu_percent": round(peaks.get(pid, 0.0), 1), "private_mb": round(private / 2**20, 1)}
                       for pid, (name, seconds, private, _) in last.items()},
    }
    result["passed"] = result["avg_cpu_percent"] <= CPU_BUDGET and result["max_private_mb"] <= MEMORY_BUDGET_MB
    if args.json:
        print(json.dumps(result))
    else:
        print(f"samples={result['samples']} processes={result['processes']} avg_cpu={result['avg_cpu_percent']:.3f}% max_cpu={result['max_cpu_percent']:.3f}% "
              f"max_private={result['max_private_mb']:.1f}MB max_rss={result['max_rss_mb']:.1f}MB")
        print(f"{'PASS' if result['passed'] else 'FAIL'} (budgets: avg_cpu <= {CPU_BUDGET}%, max_private_working_set <= {MEMORY_BUDGET_MB:.0f}MB)")
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
