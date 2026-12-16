"""Pure-function checks of the device parsers and the report merger: `python3 -m unittest`
from this directory. fixtures/notification_dump.txt and the inline dumpsys excerpts are
synthetic (written from the AOSP dump layout) until real captures replace them."""
import math
import unittest
from pathlib import Path

import device
import report

FIXTURE = Path(__file__).with_name("fixtures") / "notification_dump.txt"
PACKAGE = "com.example.reach"


class NotificationDump(unittest.TestCase):
    def test_probes_of_the_package_carry_the_record_update_time(self):
        found = device.parse_notifications(FIXTURE.read_text(), PACKAGE)
        self.assertEqual(sorted((r["n"], r["sent_ms"], r["posted_ms"]) for r in found), [
            (1, 1765871940300, 1765872000412),  # first seen in a later update: its update time
            (2, 1765872000300, 1765872000412),
            (3, 1765872060300, 1765872060471),  # unindented bigText line keeps the record open
        ])
        self.assertEqual({r["key"] for r in found},
                         {"0|com.example.reach|7|conv:p2p-1|10234", "0|com.example.reach|8|conv:p2p-2|10234"})

    def test_other_packages_and_archive_lines_are_ignored(self):
        self.assertEqual(device.parse_notifications(FIXTURE.read_text(), "com.other.app")[0]["n"], 9)
        self.assertEqual(device.parse_notifications(FIXTURE.read_text(), "com.absent"), [])

    def test_record_without_times_keeps_the_probe(self):
        dump = ("    NotificationRecord(0x1: pkg=p user=UserHandle{0} id=1 tag=null importance=4 "
                "key=0|p|1|null|10001: Notification(channel=c))\n          android.text=String (probe#4 sent=5)\n")
        self.assertEqual(device.parse_notifications(dump, "p"),
                         [{"n": 4, "sent_ms": 5, "posted_ms": None, "key": "0|p|1|null|10001"}])


class ResourceDumps(unittest.TestCase):
    def test_device_clock(self):
        self.assertEqual(device.parse_device_ms("1765872000123\r\n"), 1765872000123)
        self.assertEqual(device.parse_device_ms("1765872000\n"), 1765872000000)
        self.assertIsNone(device.parse_device_ms("1765872000N"))

    def test_uid_and_pss(self):
        self.assertEqual(device.parse_uid("  Package [com.example.reach] (3f1):\n    userId=10234\n"), 10234)
        self.assertEqual(device.parse_meminfo_pss(
            "           TOTAL PSS:    45678            TOTAL RSS:    98765       TOTAL SWAP PSS:      123"), 45678)
        self.assertEqual(device.parse_meminfo_pss("                TOTAL    51234    40000"), 51234)
        self.assertIsNone(device.parse_meminfo_pss("No process found for: com.example.reach"))

    def test_netstats_sums_untagged_entries_of_the_uid(self):
        dump = """UID stats:
  History since boot:
  ident=[{type=WIFI, ratType=COMBINED, metered=false, defaultNetwork=true}] uid=10234 set=DEFAULT tag=0x0
    NetworkStatsHistory: bucketDuration=3600
      st=1765868400 rb=1000 rp=10 tb=500 tp=5 op=0
      st=1765872000 rb=200 rp=2 tb=100 tp=1 op=0
  ident=[{type=WIFI, ratType=COMBINED, metered=false, defaultNetwork=true}] uid=10234 set=FOREGROUND tag=0x0
    NetworkStatsHistory: bucketDuration=3600
      st=1765872000 rb=50 rp=1 tb=25 tp=1 op=0
  ident=[{type=WIFI, ratType=COMBINED, metered=false, defaultNetwork=true}] uid=10234 set=DEFAULT tag=0xffffff01
    NetworkStatsHistory: bucketDuration=3600
      st=1765872000 rb=999 rp=1 tb=999 tp=1 op=0
  ident=[{type=WIFI, ratType=COMBINED, metered=false, defaultNetwork=true}] uid=10100 set=DEFAULT tag=0x0
    NetworkStatsHistory: bucketDuration=3600
      st=1765872000 rb=7 rp=1 tb=7 tp=1 op=0
"""
        self.assertEqual(device.parse_netstats_uid(dump, 10234), (1250, 625))
        self.assertIsNone(device.parse_netstats_uid(dump, 10999))

    def test_battery_lines_of_the_uid(self):
        dump = ("  Estimated power use (mAh):\n    UID u0a100: 9.0 ( cpu=9.0 )\n"
                "    UID u0a234: 1.23 fg: 0.50 bg: 0.73 ( cpu=0.90 )\n  u0a234:\n"
                "    Total cpu time: u=12s 345ms s=1s 23ms\n")
        self.assertEqual(device.battery_lines(dump, 10234), [
            "UID u0a234: 1.23 fg: 0.50 bg: 0.73 ( cpu=0.90 )", "u0a234:", "Total cpu time: u=12s 345ms s=1s 23ms"])


def clock(host, dev):
    return {"kind": "clock", "host_ms": host, "device_ms": dev, "rtt_ms": 20}


def scenario(name, phase, host):
    return {"kind": "scenario", "name": name, "phase": phase, "host_ms": host}


def notification(n, sent, posted):
    return {"kind": "notification", "n": n, "sent_ms": sent, "posted_ms": posted, "seen_host_ms": 0, "key": "k"}


# Device clock 1000 ms ahead of the host; foreground [0, 2500), doze [2500, 10000).
PROBES = [{"n": n, "client_msg_id": f"c{n}", "sent_ms": n * 1000, "server_ms": n * 1000, "seq": n}
          for n in range(1, 5)] + [{"n": 5, "client_msg_id": "c5", "sent_ms": 5000, "error": "rejected"}]
DEVICE = [
    clock(0, 1000),
    scenario("foreground", "start", 0), scenario("foreground", "end", 2500),
    scenario("doze", "start", 2500), scenario("doze", "end", 10000),
    notification(1, 1000, 2200), notification(2, 2000, 3500),
    notification(4, 4000, 9500), notification(4, 4000, 9000),  # duplicate: earliest wins
    notification(99, 1, 1500),  # another run's probe
    {"kind": "step", "scenario": "doze", "cmd": "dumpsys deviceidle force-idle", "host_ms": 2600, "rc": 0, "out": ""},
    {"kind": "step", "scenario": "doze", "cmd": "am set-standby-bucket p rare", "host_ms": 2700, "rc": 255, "out": ""},
    {"kind": "poll_error", "host_ms": 3000, "rc": 1, "out": "error: no devices/emulators found"},
    clock(10000, 11000),
]


class Merge(unittest.TestCase):
    def test_rate_latency_missing_and_failures(self):
        result = report.merge(PROBES, DEVICE)
        foreground, doze = result["rows"]["foreground"], result["rows"]["doze"]
        self.assertEqual((foreground["total"], foreground["latencies"], foreground["missing"]), (2, [200, 500], []))
        self.assertEqual((doze["total"], doze["latencies"], doze["missing"]), (2, [4000], [3]))
        self.assertEqual((result["failed"], result["unmatched"]), ([5], 1))

    def test_within_window_counts_late_probes_as_missing(self):
        doze = report.merge(PROBES, DEVICE, within_ms=1000)["rows"]["doze"]
        self.assertEqual((doze["latencies"], doze["missing"]), ([], [3, 4]))

    def test_offset_is_interpolated_between_samples_and_held_outside(self):
        clocks = [clock(0, 1000), clock(9800, 11000)]  # offset 1000 -> 1200
        self.assertEqual(report.offset_at(clocks, 6000), 1100)
        self.assertEqual(report.offset_at(clocks, 0), 1000)
        self.assertEqual(report.offset_at(clocks, 20000), 1200)
        self.assertEqual(report.offset_at([], 5), 0)

    def test_probe_outside_any_window_and_open_window(self):
        rows = report.merge([{"n": 1, "sent_ms": 50_000}], [scenario("kill", "start", 60_000)])["rows"]
        self.assertEqual((rows["kill"]["total"], rows["(outside)"]["missing"]), (0, [1]))
        self.assertEqual(report.windows([scenario("kill", "start", 1)]), [("kill", 1, math.inf)])

    def test_nearest_rank_percentiles(self):
        values = list(range(1, 101))
        self.assertEqual([report.percentile(values, p) for p in (50, 95, 99)], [50, 95, 99])
        self.assertIsNone(report.percentile([], 50))

    def test_markdown_table(self):
        snapshots = {"doze": {"start": {"pss_kb": 40000, "rx_bytes": 10, "tx_bytes": 5, "battery": []},
                              "end": {"pss_kb": 41000, "rx_bytes": 30, "tx_bytes": 4, "battery": ["UID u0a234: 1.2"]}}}
        text = report.render(report.merge(PROBES, DEVICE), snapshots)
        self.assertIn("| foreground | 2/2 | 100.0% | 200 | 500 | 500 | - |", text)
        self.assertIn("| doze | 1/2 | 50.0% | 4000 | 4000 | 4000 | 3 |", text)
        self.assertIn("Send failures (not counted): 5.", text)
        self.assertIn("Failed notification polls: 1. Failed device steps (that scenario did not run as named): "
                      "doze: am set-standby-bucket p rare (rc 255).", text)
        self.assertIn("Clock offset device-host: 1000 ms at start, 1000 ms at end", text)
        self.assertIn("| doze | 40000/41000 | 20 | n/a | UID u0a234: 1.2 |", text)


if __name__ == "__main__":
    unittest.main()
