#!/usr/bin/env python3
"""Android scenario driver and collector for the reachability baseline (K0). Stdlib + adb only.

Runs one device through scenarios in order. Each scenario: a resource snapshot, setup steps,
a hold while `dumpsys notification --noredact` is polled for notifications of --package whose
text carries `probe#<n> sent=<ms>` (sent by `examples/reach_probe_sender.rs`), a second
snapshot, teardown steps (also on Ctrl-C). Polling goes on for --tail-s after the last one.
One JSON object per line goes to --out (never overwritten):

  clock         host_ms (mid of the adb call), device_ms (`date +%s%3N`), rtt_ms; taken at the
                start, after every step and at the end, so report.py can correct the skew
  scenario      name, phase start|end, host_ms; the window includes setup and teardown
  step          scenario, cmd, host_ms (before), rc, out (first 200 chars)
  poll_error    host_ms, rc, out: a notification poll that failed (report.py counts them)
  notification  n, sent_ms, posted_ms (device clock: mUpdateTimeMs, else mCreationTimeMs, else
                null), seen_host_ms (poll time), key; once per probe, first poll that shows it
  resources     scenario, phase, host_ms, pss_kb (main process), rx_bytes / tx_bytes (uid,
                since boot), battery (batterystats --charged lines of the uid)

  python3 scripts/reach/device.py --package <app id> --scenarios foreground,background,doze \\
      --hold-s 600 --out device.jsonl

End to end on the isolated local stack (scripts/live_stack.py; no remote server, fixture
accounts only):
  1. python3 scripts/live_stack.py up && eval "$(python3 scripts/live_stack.py env)"
  2. The app under test is signed in as the target user against that stack, posts system
     notifications with the message text (previews on) and holds the notification permission.
     Emulator: the host loopback is 10.0.2.2, so the app uses http://10.0.2.2:<port of
     LIVE_SMOKE_CORE_API>, ws://10.0.2.2:<port of LIVE_SMOKE_WS_A> and app id LIVE_SMOKE_APP.
     USB phone: `adb reverse tcp:<port> tcp:<port>` per port and 127.0.0.1, or
     LIVE_STACK_LAN_HOST=<LAN address> at `up` and that address. The network scenarios need
     the LAN route and USB adb: adb reverse survives wifi/data off, adb over wifi does not.
  3. Start this collector, then the sender (scenario count x hold should cover count x interval):
     RUSTC_WRAPPER= cargo run -j 2 --example reach_probe_sender -- --target <user> \\
         --count <n> --interval-ms <ms> --out probes.jsonl
  4. python3 scripts/reach/report.py probes.jsonl device.jsonl

Known limits: a probe replaced by a newer one between two polls is not seen (catch-up bursts
into one collapsed notification); several probes first seen in one record share its update
time. The device should have no lock-screen credential (reboot waits for boot only).

Unverified until a device run: every adb command here (setup/teardown rc are logged), the
notification record format the parser assumes (fixtures/notification_dump.txt is synthetic),
the meminfo/netstats/batterystats line formats, and 10.0.2.2 being cut by `svc wifi/data`.
"""
import argparse
import json
import re
import subprocess
import sys
import time

LAUNCH = "monkey -p {pkg} -c android.intent.category.LAUNCHER 1"
WAKE = "input keyevent KEYCODE_WAKEUP"
HOME = "input keyevent KEYCODE_HOME"
SLEEP = "input keyevent KEYCODE_SLEEP"
UNPLUG = "dumpsys battery unplug"
REPLUG = "dumpsys battery reset"
BACKGROUND = [WAKE, LAUNCH, HOME]
REBOOT = "@reboot"
# name: (setup leaving the device in the held state, teardown restoring device settings).
SCENARIOS = {
    "foreground": ([WAKE, LAUNCH], []),
    "background": (BACKGROUND, []),
    "screen-off": (BACKGROUND + [SLEEP], [WAKE]),
    "doze": (BACKGROUND + [UNPLUG, SLEEP, "dumpsys deviceidle force-idle"],
             ["dumpsys deviceidle unforce", REPLUG, WAKE]),
    "standby-rare": (BACKGROUND + [UNPLUG, "am set-standby-bucket {pkg} rare"],
                     ["am set-standby-bucket {pkg} active", REPLUG]),
    "standby-restricted": (BACKGROUND + [UNPLUG, "am set-standby-bucket {pkg} restricted"],
                           ["am set-standby-bucket {pkg} active", REPLUG]),
    "low-power": (BACKGROUND + [UNPLUG, "settings put global low_power 1"],
                  ["settings put global low_power 0", REPLUG]),
    "kill": (BACKGROUND + ["am kill {pkg}"], []),
    "force-stop": (["am force-stop {pkg}"], []),
    "wifi-off": (BACKGROUND + ["svc wifi disable"], ["svc wifi enable"]),
    "offline": (BACKGROUND + ["svc wifi disable", "svc data disable"],
                ["svc wifi enable", "svc data enable"]),
    "reboot": ([REBOOT], []),
}

RECORD = re.compile(r"^( *)NotificationRecord\(0x[0-9a-f]+: pkg=(\S+) .*?key=(.*?): Notification\(")
PROBE = re.compile(r"probe#(\d+) sent=(\d+)")


def now_ms():
    return time.time_ns() // 1_000_000


# ------------------------------------------------------------ pure parsers --
def notification_blocks(dump):
    """(pkg, key, text) per NotificationRecord. A block ends at the next record or a line indented
    1..record-indent; unindented lines continue it (multi-line extras are printed raw)."""
    head, lines = None, []
    for line in dump.splitlines():
        match = RECORD.match(line)
        indent = len(line) - len(line.lstrip(" "))
        if head and (match or (line.strip() and 0 < indent <= head[0])):
            yield head[1], head[2], "\n".join(lines)
            head = None
        if match:
            head, lines = (len(match.group(1)), match.group(2), match.group(3)), [line]
        elif head:
            lines.append(line)
    if head:
        yield head[1], head[2], "\n".join(lines)


def parse_notifications(dump, package):
    """Probes in the package's notification records, earliest posted time per probe."""
    found = {}
    for pkg, key, text in notification_blocks(dump):
        if pkg != package:
            continue
        posted = re.search(r"mUpdateTimeMs=(\d+)", text) or re.search(r"mCreationTimeMs=(\d+)", text)
        posted_ms = int(posted.group(1)) if posted else None
        for n, sent in PROBE.findall(text):
            ident = (int(n), int(sent))
            old = found.get(ident, {}).get("posted_ms")
            if ident not in found or (posted_ms is not None and (old is None or posted_ms < old)):
                found[ident] = {"n": ident[0], "sent_ms": ident[1], "posted_ms": posted_ms, "key": key}
    return list(found.values())


def parse_device_ms(out):
    """`date +%s%3N`; a toybox without %N support yields seconds only."""
    text = out.strip()
    if text.isdigit() and len(text) == 13:
        return int(text)
    if text.isdigit() and len(text) == 10:
        return int(text) * 1000
    return None


def parse_uid(package_dump):
    match = re.search(r"\buserId=(\d+)", package_dump)
    return int(match.group(1)) if match else None


def parse_meminfo_pss(text):
    match = re.search(r"TOTAL PSS:\s+(\d+)", text) or re.search(r"^\s*TOTAL\s+(\d+)", text, re.M)
    return int(match.group(1)) if match else None


def parse_netstats_uid(text, uid):
    """Summed rx/tx bytes of the uid's untagged entries (`dumpsys netstats --uid`)."""
    rx = tx = 0
    counting = found = False
    for line in text.splitlines():
        ident = re.search(r"\buid=(-?\d+) set=\S+ tag=(\S+)", line)
        if ident:
            counting = int(ident.group(1)) == uid and ident.group(2) == "0x0"
            found = found or counting
            continue
        bucket = re.search(r"\bst=\d+ rb=(\d+) rp=\d+ tb=(\d+)", line)
        if counting and bucket:
            rx += int(bucket.group(1))
            tx += int(bucket.group(2))
    return (rx, tx) if found else None


def battery_lines(text, uid):
    """batterystats lines naming the app uid (u0a<n>) or a cpu time; raw, formats vary by release."""
    label = f"u{uid // 100000}a{uid % 100000 - 10000}:" if uid and uid % 100000 >= 10000 else None
    picked = [line.strip() for line in text.splitlines()
              if (label and label in line) or "cpu time" in line.lower()]
    return picked[:8]


# ----------------------------------------------------------------- device --
class Collector:
    def __init__(self, package, serial, out, poll_s):
        self.package, self.out, self.poll_s = package, out, poll_s
        self.adb_prefix = ["adb"] + (["-s", serial] if serial else [])
        self.scenario, self.seen, self.uid = None, set(), None

    def adb(self, *args, timeout=60):
        try:
            done = subprocess.run(self.adb_prefix + list(args), capture_output=True, text=True,
                                  timeout=timeout)
            return done.returncode, done.stdout + done.stderr
        except subprocess.TimeoutExpired:
            return -1, f"timeout after {timeout} s"

    def shell(self, command, timeout=60):
        return self.adb("shell", command, timeout=timeout)

    def emit(self, kind, **fields):
        self.out.write(json.dumps({"kind": kind, **fields}) + "\n")
        self.out.flush()

    def clock(self):
        before = now_ms()
        _, out = self.shell("date +%s%3N", timeout=10)
        after = now_ms()
        device_ms = parse_device_ms(out)
        if device_ms is not None:
            self.emit("clock", host_ms=(before + after) // 2, device_ms=device_ms, rtt_ms=after - before)

    def reboot(self):
        rc, out = self.adb("reboot")
        self.adb("wait-for-disconnect", timeout=120)
        self.adb("wait-for-device", timeout=300)
        deadline = time.monotonic() + 300
        while time.monotonic() < deadline:
            if self.shell("getprop sys.boot_completed", timeout=10)[1].strip() == "1":
                return rc, out
            time.sleep(2)
        return -1, "boot not completed within 300 s"

    def step(self, command):
        command = command.format(pkg=self.package)
        started = now_ms()
        rc, out = self.reboot() if command == REBOOT else self.shell(command)
        self.emit("step", scenario=self.scenario, cmd=command, host_ms=started, rc=rc, out=out.strip()[:200])
        self.clock()

    def poll(self):
        rc, dump = self.shell("dumpsys notification --noredact", timeout=30)
        if rc != 0:
            self.emit("poll_error", host_ms=now_ms(), rc=rc, out=dump.strip()[:200])
            return
        seen_host_ms = now_ms()
        for record in parse_notifications(dump, self.package):
            ident = (record["n"], record["sent_ms"])
            if ident not in self.seen:
                self.seen.add(ident)
                self.emit("notification", seen_host_ms=seen_host_ms, **record)

    def hold(self, seconds):
        deadline = time.monotonic() + seconds
        while True:
            self.poll()
            left = deadline - time.monotonic()
            if left <= 0:
                return
            time.sleep(min(self.poll_s, left))

    def resources(self, phase):
        if self.uid is None:
            self.uid = parse_uid(self.shell(f"dumpsys package {self.package}")[1])
        _, meminfo = self.shell(f"dumpsys meminfo {self.package}")
        self.shell("dumpsys netstats --poll")
        _, netstats = self.shell("dumpsys netstats --uid")
        _, battery = self.shell(f"dumpsys batterystats --charged {self.package}", timeout=120)
        rx_tx = parse_netstats_uid(netstats, self.uid) if self.uid is not None else None
        self.emit("resources", scenario=self.scenario, phase=phase, host_ms=now_ms(),
                  pss_kb=parse_meminfo_pss(meminfo), rx_bytes=rx_tx and rx_tx[0],
                  tx_bytes=rx_tx and rx_tx[1], battery=battery_lines(battery, self.uid))

    def run(self, name, hold_s):
        setup, teardown = SCENARIOS[name]
        self.scenario = name
        self.emit("scenario", name=name, phase="start", host_ms=now_ms())
        self.resources("start")
        try:
            for command in setup:
                self.step(command)
            self.hold(hold_s)
            self.resources("end")
        finally:
            for command in teardown:
                self.step(command)
            self.emit("scenario", name=name, phase="end", host_ms=now_ms())
            self.scenario = None


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter,
                                     epilog="scenarios: " + ", ".join(SCENARIOS))
    parser.add_argument("--package", required=True, help="application id of the app under test")
    parser.add_argument("--scenarios", required=True, help="comma-separated, run in this order")
    parser.add_argument("--hold-s", type=float, default=600, help="hold per scenario (default 600)")
    parser.add_argument("--poll-s", type=float, default=2, help="notification poll interval (default 2)")
    parser.add_argument("--tail-s", type=float, default=120, help="polling after the last scenario (default 120)")
    parser.add_argument("--serial", help="adb serial when several devices are attached")
    parser.add_argument("--out", required=True, help="JSONL output; must not exist yet")
    args = parser.parse_args()
    names = [name.strip() for name in args.scenarios.split(",") if name.strip()]
    unknown = [name for name in names if name not in SCENARIOS]
    if unknown or not names:
        parser.error(f"unknown scenarios {unknown}; known: {', '.join(SCENARIOS)}")
    try:
        out = open(args.out, "x")
    except FileExistsError:
        parser.error(f"{args.out} exists; captures are never overwritten")
    with out:
        collector = Collector(args.package, args.serial, out, args.poll_s)
        collector.clock()
        for name in names:
            collector.run(name, args.hold_s)
        collector.hold(args.tail_s)
        collector.clock()
    return 0


if __name__ == "__main__":
    sys.exit(main())
