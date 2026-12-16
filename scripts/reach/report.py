#!/usr/bin/env python3
"""Join the probe sender's JSONL with the device collector's JSONL into markdown tables.

  python3 scripts/reach/report.py probes.jsonl device.jsonl [--within-s 60]

A probe is delivered when a notification record carries its `probe#<n> sent=<ms>` (with
--within-s: posted within that many seconds). Latency = posted time on the host clock minus
the probe's sent_ms (both host clock: the sender runs on the stack's machine). Device times are
moved to the host clock with the device-minus-host offset of the `clock` samples, interpolated
linearly between samples and held beyond the first and last (a sample is exact to rtt_ms / 2,
the report prints the largest); without samples the offset is 0
(the sender's own `--listen` output). A probe belongs to the scenario whose window contains its
sent time, else to "(outside)". Send failures are listed apart and not counted; percentiles are
nearest-rank. Failed device steps and notification polls are listed under the table: a scenario
whose setup failed, or a gap in polling, makes its row not a measurement of that state.
"""
import argparse
import json
import math
import sys

OUTSIDE = "(outside)"


def load(path):
    with open(path) as lines:
        return [json.loads(line) for line in lines if line.strip()]


def offset_at(clocks, device_ms):
    """Device-minus-host offset at a device time; `clocks` sorted by device_ms."""
    points = [(c["device_ms"], c["device_ms"] - c["host_ms"]) for c in clocks]
    if not points:
        return 0
    if device_ms <= points[0][0]:
        return points[0][1]
    for (d0, o0), (d1, o1) in zip(points, points[1:]):
        if device_ms <= d1:
            return o1 if d1 == d0 else o0 + (o1 - o0) * (device_ms - d0) / (d1 - d0)
    return points[-1][1]


def percentile(values, p):
    ordered = sorted(values)
    return ordered[max(0, math.ceil(p / 100 * len(ordered)) - 1)] if ordered else None


def windows(device):
    """(name, start, end) in start order; a scenario left open ends at +inf."""
    found, open_at = [], {}
    for record in device:
        if record.get("kind") != "scenario":
            continue
        if record["phase"] == "start":
            open_at[record["name"]] = len(found)
            found.append([record["name"], record["host_ms"], math.inf])
        elif record["name"] in open_at:
            found[open_at.pop(record["name"])][2] = record["host_ms"]
    return [tuple(window) for window in found]


def merge(probes, device, within_ms=None):
    clocks = sorted((r for r in device if r.get("kind") == "clock"), key=lambda r: r["device_ms"])
    arrivals = {}
    for record in device:
        if record.get("kind") != "notification":
            continue
        posted = record.get("posted_ms")
        at = posted - offset_at(clocks, posted) if posted is not None else record["seen_host_ms"]
        ident = (record["n"], record["sent_ms"])
        arrivals[ident] = min(arrivals.get(ident, at), at)
    spans = windows(device)
    rows = {name: {"total": 0, "latencies": [], "missing": []} for name, _, _ in spans}
    failed = []
    for probe in probes:
        if "error" in probe:
            failed.append(probe["n"])
            continue
        name = next((n for n, start, end in spans if start <= probe["sent_ms"] < end), OUTSIDE)
        row = rows.setdefault(name, {"total": 0, "latencies": [], "missing": []})
        row["total"] += 1
        at = arrivals.pop((probe["n"], probe["sent_ms"]), None)
        latency = None if at is None else at - probe["sent_ms"]
        if latency is None or (within_ms is not None and latency > within_ms):
            row["missing"].append(probe["n"])
        else:
            row["latencies"].append(latency)
    failed_steps = [f"{r['scenario']}: {r['cmd']} (rc {r['rc']})"
                    for r in device if r.get("kind") == "step" and r["rc"] != 0]
    poll_errors = sum(1 for r in device if r.get("kind") == "poll_error")
    return {"rows": rows, "failed": failed, "unmatched": len(arrivals), "clocks": clocks,
            "failed_steps": failed_steps, "poll_errors": poll_errors}


def resources(device):
    """scenario -> {phase: record}."""
    found = {}
    for record in device:
        if record.get("kind") == "resources":
            found.setdefault(record["scenario"], {})[record["phase"]] = record
    return found


def ms(value):
    return "-" if value is None else str(round(value))


def delta(snapshots, field):
    start, end = (snapshots.get(phase, {}).get(field) for phase in ("start", "end"))
    return "n/a" if start is None or end is None or end < start else str(end - start)


def render(result, snapshots):
    out = ["| scenario | delivered/total | rate | p50 ms | p95 ms | p99 ms | missing probes |",
           "| --- | --- | --- | --- | --- | --- | --- |"]
    for name, row in result["rows"].items():
        delivered, total = len(row["latencies"]), row["total"]
        rate = f"{100 * delivered / total:.1f}%" if total else "-"
        missing = ", ".join(map(str, row["missing"])) or "-"
        p50, p95, p99 = (ms(percentile(row["latencies"], p)) for p in (50, 95, 99))
        out.append(f"| {name} | {delivered}/{total} | {rate} | {p50} | {p95} | {p99} | {missing} |")
    out.append("")
    out.append(f"Send failures (not counted): {', '.join(map(str, result['failed'])) or 'none'}. "
               f"Notifications matching no probe of this run: {result['unmatched']}.")
    out.append(f"Failed notification polls: {result['poll_errors']}. Failed device steps "
               f"(that scenario did not run as named): {'; '.join(result['failed_steps']) or 'none'}.")
    clocks = result["clocks"]
    if clocks:
        first, last = (c["device_ms"] - c["host_ms"] for c in (clocks[0], clocks[-1]))
        out.append(f"Clock offset device-host: {first} ms at start, {last} ms at end "
                   f"({len(clocks)} samples, max rtt {max(c['rtt_ms'] for c in clocks)} ms).")
    else:
        out.append("No clock samples: device times taken as host times.")
    if snapshots:
        out += ["", "| scenario | PSS start/end KB | rx bytes | tx bytes | batterystats at end |",
                "| --- | --- | --- | --- | --- |"]
        for name, snap in snapshots.items():
            pss = "/".join(ms(snap.get(p, {}).get("pss_kb")) for p in ("start", "end"))
            battery = "; ".join(snap.get("end", {}).get("battery") or []) or "-"
            out.append(f"| {name} | {pss} | {delta(snap, 'rx_bytes')} | {delta(snap, 'tx_bytes')} | {battery} |")
    return "\n".join(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("probes", help="reach_probe_sender output")
    parser.add_argument("device", help="device.py output, or reach_probe_sender --listen output")
    parser.add_argument("--within-s", type=float, help="count a probe only if posted within T seconds")
    args = parser.parse_args()
    device = load(args.device)
    within_ms = None if args.within_s is None else args.within_s * 1000
    print(render(merge(load(args.probes), device, within_ms), resources(device)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
