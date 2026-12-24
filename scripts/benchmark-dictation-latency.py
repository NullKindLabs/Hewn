#!/usr/bin/env python3
"""Benchmark CLI vs optional warm speech helper with paired runs.

This harness measures the Rust worker path in one process so the helper is actually reused
across runs. The full app release-to-paste and confirmation numbers come from the app's
opt-in local latency diagnostics. Output contains only numeric timings, parity booleans and
process-tree memory samples; transcript text and file paths are never logged.
"""

import argparse
import json
import math
import subprocess
import sys
import threading
import time
from collections import defaultdict


def percentile(values, p):
    if not values:
        return None
    ordered = sorted(values)
    if len(ordered) == 1:
        return float(ordered[0])
    k = (len(ordered) - 1) * p
    lo = math.floor(k)
    hi = math.ceil(k)
    if lo == hi:
        return float(ordered[int(k)])
    return ordered[lo] + (ordered[hi] - ordered[lo]) * (k - lo)


def median(values):
    return percentile(values, 0.5)


def process_tree(root_pid):
    try:
        output = subprocess.check_output(
            ["ps", "-axo", "pid=,ppid=,rss=,comm="],
            text=True,
            stderr=subprocess.DEVNULL,
        )
    except Exception:
        return {}
    processes = {}
    for line in output.splitlines():
        parts = line.split(None, 3)
        if len(parts) < 4:
            continue
        try:
            pid = int(parts[0])
            ppid = int(parts[1])
            rss_kb = int(parts[2])
        except ValueError:
            continue
        processes[pid] = (ppid, rss_kb, parts[3])
    descendants = {}
    stack = [root_pid]
    seen = set()
    while stack:
        parent = stack.pop()
        for pid, (ppid, rss_kb, comm) in processes.items():
            if ppid == parent and pid not in seen:
                seen.add(pid)
                descendants[pid] = (rss_kb, comm)
                stack.append(pid)
    return descendants


class RssSampler(threading.Thread):
    def __init__(self, root_pid):
        super().__init__(daemon=True)
        self.root_pid = root_pid
        self.stop_event = threading.Event()
        self.idle_event = threading.Event()
        self.samples = 0
        self.peak_total_mb = 0.0
        self.peak_helper_mb = 0.0
        self.idle_helper_mb = []

    def run(self):
        while not self.stop_event.is_set():
            tree = process_tree(self.root_pid)
            if tree:
                self.samples += 1
                total_mb = sum(rss for rss, _ in tree.values()) / 1024.0
                self.peak_total_mb = max(self.peak_total_mb, total_mb)
                helpers = [
                    rss
                    for rss, comm in tree.values()
                    if "whisper-helper" in comm or "hewn-whisper" in comm
                ]
                if helpers:
                    helper_mb = max(helpers) / 1024.0
                    self.peak_helper_mb = max(self.peak_helper_mb, helper_mb)
                    if self.idle_event.is_set():
                        self.idle_helper_mb.append(helper_mb)
            time.sleep(0.05)


def summarize(values):
    if not values:
        return {"count": 0, "medianMs": None, "p95Ms": None, "minMs": None, "maxMs": None}
    return {
        "count": len(values),
        "medianMs": round(median(values), 2),
        "p95Ms": round(percentile(values, 0.95), 2),
        "minMs": round(min(values), 2),
        "maxMs": round(max(values), 2),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--hewn-bin",
        default="hewn",
        help="Path to the release hewn CLI binary (default: hewn on PATH)",
    )
    parser.add_argument("--data-dir", default=None, help="Afterquill local data folder")
    parser.add_argument("--wav", action="append", required=True, help="16 kHz mono WAV clip; repeat for short/medium/long")
    parser.add_argument("--runs", type=int, default=31, help="Runs per clip (default 31: 1 cold + 30 warm)")
    parser.add_argument("--mode", choices=["both", "cli", "helper"], default="both")
    parser.add_argument("--lang", default="auto", help="Spoken language hint")
    parser.add_argument("--model", default=None, help="Installed speech model id")
    parser.add_argument("--helper-bin", default=None, help="Explicit helper binary for the dev CLI")
    parser.add_argument("--timeout-ms", type=int, default=120000)
    parser.add_argument("--idle-hold-ms", type=int, default=800, help="Keep helper alive briefly after runs for idle RSS sampling")
    parser.add_argument("--out", default=None, help="Optional path for the JSON report")
    args = parser.parse_args()

    command = [
        args.hewn_bin,
        "benchmark",
        "--runs",
        str(args.runs),
        "--mode",
        args.mode,
        "--lang",
        args.lang,
        "--timeout-ms",
        str(args.timeout_ms),
        "--idle-hold-ms",
        str(args.idle_hold_ms),
    ]
    if args.data_dir:
        command += ["--data-dir", args.data_dir]
    if args.model:
        command += ["--model", args.model]
    if args.helper_bin:
        command += ["--helper-bin", args.helper_bin]
    for wav in args.wav:
        command += ["--wav", wav]

    expected_records = len(args.wav) * args.runs * (2 if args.mode == "both" else 1)
    process = subprocess.Popen(
        command,
        stdout=subprocess.PIPE,
        stderr=None,
        text=True,
        bufsize=1,
    )
    sampler = RssSampler(process.pid)
    sampler.start()
    records = []
    assert process.stdout is not None
    for line in process.stdout:
        line = line.strip()
        if not line:
            continue
        try:
            record = json.loads(line)
        except json.JSONDecodeError:
            print(f"benchmark produced non-JSON output: {line[:120]}", file=sys.stderr)
            process.kill()
            return 2
        records.append(record)
        if len(records) >= expected_records:
            sampler.idle_event.set()
    return_code = process.wait()
    sampler.stop_event.set()
    sampler.join(timeout=2.0)
    if return_code != 0:
        print(f"benchmark exited with status {return_code}", file=sys.stderr)
        return return_code

    clips = defaultdict(lambda: {"cli": [], "helper": []})
    for record in records:
        clips[record["clipIndex"]][record["requestedMode"]].append(record)

    report_clips = []
    for clip_index in sorted(clips):
        cli_records = sorted(clips[clip_index]["cli"], key=lambda r: r["run"])
        helper_records = sorted(clips[clip_index]["helper"], key=lambda r: r["run"])
        cli_by_run = {r["run"]: r for r in cli_records}
        warm_helper = [
            r
            for r in helper_records
            if not r["coldStart"] and not r["fallbackFromHelper"] and r["worker"] == "helper"
        ]
        cold_helper = [r for r in helper_records if r["coldStart"]]
        fallback_helper = [r for r in helper_records if r["fallbackFromHelper"]]
        paired_cli = [cli_by_run[r["run"]] for r in warm_helper if r["run"] in cli_by_run]
        paired_helper = [r for r in warm_helper if r["run"] in cli_by_run]
        parity_values = [
            r["outputMatchesCli"]
            for r in helper_records
            if r["outputMatchesCli"] is not None
        ]
        cli_summary = summarize([r["totalMs"] for r in cli_records])
        cli_summary["modelLoadMs"] = summarize(
            [r["modelLoadMs"] for r in cli_records if r["modelLoadMs"] is not None]
        )["medianMs"]
        cli_summary["inferenceMs"] = summarize(
            [r["inferenceMs"] for r in cli_records if r["inferenceMs"] is not None]
        )["medianMs"]
        helper_warm_summary = summarize([r["totalMs"] for r in warm_helper])
        helper_warm_summary["inferenceMs"] = summarize(
            [r["inferenceMs"] for r in warm_helper if r["inferenceMs"] is not None]
        )["medianMs"]
        paired_cli_summary = summarize([r["totalMs"] for r in paired_cli])
        paired_helper_summary = summarize([r["totalMs"] for r in paired_helper])
        reduction = None
        if paired_cli_summary["medianMs"] and paired_helper_summary["medianMs"] is not None:
            reduction = round(
                (1.0 - paired_helper_summary["medianMs"] / paired_cli_summary["medianMs"]) * 100.0,
                2,
            )
        p95_delta = None
        if paired_cli_summary["p95Ms"] is not None and paired_helper_summary["p95Ms"] is not None:
            p95_delta = round(paired_helper_summary["p95Ms"] - paired_cli_summary["p95Ms"], 2)
        report_clips.append(
            {
                "clipIndex": clip_index,
                "cli": cli_summary,
                "helperWarm": helper_warm_summary,
                "pairedWarm": {
                    "cli": paired_cli_summary,
                    "helper": paired_helper_summary,
                    "medianReductionPct": reduction,
                    "p95DeltaMs": p95_delta,
                },
                "helperCold": {
                    "count": len(cold_helper),
                    "totalMs": cold_helper[0]["totalMs"] if cold_helper else None,
                    "modelLoadMs": cold_helper[0]["modelLoadMs"] if cold_helper else None,
                    "inferenceMs": cold_helper[0]["inferenceMs"] if cold_helper else None,
                    "launchMs": cold_helper[0]["launchMs"] if cold_helper else None,
                },
                "fallbackCount": len(fallback_helper),
                "outputParity": {
                    "compared": len(parity_values),
                    "allMatch": all(parity_values) if parity_values else None,
                    "mismatches": sum(1 for value in parity_values if not value),
                },
            }
        )

    report = {
        "schemaVersion": 1,
        "note": "Worker-path benchmark in one CLI process; use app opt-in latency diagnostics for end-to-end release-to-paste and confirmation.",
        "runsPerClip": args.runs,
        "mode": args.mode,
        "clips": report_clips,
        "rssSampling": {
            "samples": sampler.samples,
            "peakDescendantRssMb": round(sampler.peak_total_mb, 2),
            "peakHelperRssMb": round(sampler.peak_helper_mb, 2),
            "idleHelperRssMedianMb": round(median(sampler.idle_helper_mb), 2)
            if sampler.idle_helper_mb
            else None,
        },
    }
    rendered = json.dumps(report, indent=2, sort_keys=True)
    if args.out:
        with open(args.out, "w", encoding="utf-8") as handle:
            handle.write(rendered + "\n")
    print(rendered)
    return 0


if __name__ == "__main__":
    sys.exit(main())
