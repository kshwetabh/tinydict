#!/usr/bin/env python3
"""A/B benchmark of `tinydict file` binaries on one or more WAV files.

Usage:
    scripts/bench.py [-n RUNS] <binary-a> [<binary-b> ...] -- <wav> [<wav> ...]

Runs the binaries interleaved (alternating order per round) to reduce drift from
background load, and reports per-clip minimum/median `transcribe` wall time from
tinydict's own stderr, total CPU time (user+sys), wall time and peak RSS, plus
whether all binaries produced the same transcript.
"""

import argparse
import os
import re
import statistics
import sys
import tempfile
import time


def run(binary, wav):
    out = tempfile.TemporaryFile()
    err = tempfile.TemporaryFile()
    t0 = time.monotonic()
    pid = os.fork()
    if pid == 0:
        os.dup2(out.fileno(), 1)
        os.dup2(err.fileno(), 2)
        os.execvp(binary, [binary, "file", wav])
    _, status, ru = os.wait4(pid, 0)
    wall = time.monotonic() - t0
    out.seek(0)
    err.seek(0)
    stdout = out.read().decode(errors="replace").strip()
    stderr = err.read().decode(errors="replace")
    m = re.search(r"transcribe\s+([0-9.]+)\s+s", stderr)
    transcribe = float(m.group(1)) if m else float("nan")
    return {
        "transcribe": transcribe,
        "wall": wall,
        "cpu": ru.ru_utime + ru.ru_stime,
        "rss_mb": ru.ru_maxrss / 1024.0,
        "rc": os.waitstatus_to_exitcode(status),
        "text": stdout,
    }


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("-n", "--runs", type=int, default=5, help="rounds per binary per WAV (default 5)")
    ap.add_argument("args", nargs=argparse.REMAINDER, help="binaries -- wav files")
    ns = ap.parse_args()
    args = ns.args
    if "--" not in args:
        ap.error("expected: <binary>... -- <wav>...")
    i = args.index("--")
    binaries = args[:i]
    wavs = args[i + 1 :]
    if not binaries or not wavs:
        ap.error("expected at least one binary and one WAV")

    print(f"runs={ns.runs}  (~means median, min is bold figure in the first column)")
    for wav in wavs:
        res = {b: [] for b in binaries}
        for r in range(ns.runs):
            order = binaries if r % 2 == 0 else list(reversed(binaries))
            for b in order:
                res[b].append(run(b, wav))
        texts = {b: rows[-1]["text"] for b, rows in res.items()}
        same = len(set(texts.values())) == 1
        print(f"\n== {wav} ==")
        for b in binaries:
            rows = res[b]
            tr = [x["transcribe"] for x in rows]
            cpu = [x["cpu"] for x in rows]
            wall = [x["wall"] for x in rows]
            rss = [x["rss_mb"] for x in rows]
            fails = sum(1 for x in rows if x["rc"] != 0)
            print(
                f"  {os.path.basename(b):16} transcribe min={min(tr):.3f}s med={statistics.median(tr):.3f}s  "
                f"cpu min={min(cpu):.3f}s  wall min={min(wall):.3f}s  peak_rss={max(rss):.1f} MB"
                + (f"  FAILED({fails})" if fails else "")
            )
        print("  transcripts: " + ("identical" if same else "DIFFER"))
        if not same:
            for b in binaries:
                print(f"    {os.path.basename(b)}: {texts[b][:120]!r}")


if __name__ == "__main__":
    sys.exit(main())
