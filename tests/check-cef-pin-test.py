#!/usr/bin/env python3
"""scripts/check-cef-pin.py on a recorded index: green on a fresh pin, red on an old one, on one
behind a newer build, and when the index can't answer. No network.
Usage: tests/check-cef-pin-test.py"""
import contextlib
import datetime
import importlib.util
import io
import json
import pathlib
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent.parent / "scripts" / "check-cef-pin.py"
spec = importlib.util.spec_from_file_location("check_cef_pin", SCRIPT)
cef = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cef)

# From CEF's index on 2026-12-23: the version, its channel, and the date of its macosarm64 minimal archive.
RECORDED = [
    ("160.1.0+g2ac1e63+chromium-160.0.8195.19", "beta", "2026-12-17T07:04:41.922000Z"),
    ("156.0.35+gee5e2fa+chromium-156.0.8078.149", "stable", "2026-12-14T07:39:20.042000Z"),
    ("158.0.7+g8900448+chromium-158.0.8127.108", "stable", "2026-12-03T05:25:57.238000Z"),
    ("156.0.30+g6028375+chromium-156.0.8078.96", "stable", "2026-11-13T05:23:39.321000Z"),
    ("156.0.28+g57389f0+chromium-156.0.8078.88", "stable", "2026-11-11T05:05:12.692000Z"),
    ("156.0.26+g8ea0c73+chromium-156.0.8078.88", "stable", "2026-11-07T05:24:27.306000Z"),
    ("156.0.15+gcf671c0+chromium-156.0.8078.80", "stable", "2026-10-31T05:44:11.781000Z"),
    ("144.0.36+g78619fd+chromium-144.0.7559.264", "stable", "2026-10-02T09:11:24.929000Z"),
    ("154.0.33+ga03e714+chromium-154.0.8037.94", "stable", "2026-10-02T06:53:09.140000Z"),
]


def archive(version):
    return f"cef_binary_{version}_macosarm64_minimal.tar.xz"


def index(builds):
    return {"macosarm64": {"versions": [
        {"cef_version": version, "channel": channel, "chromium_version": version.split("chromium-")[1],
         "files": [{"type": "minimal", "name": archive(version), "last_modified": date}]}
        for version, channel, date in builds]}}


def full(short):
    return next(version for version, _, _ in RECORDED if version.startswith(short + "+"))


def pin(short):
    return f"# a comment\nCEF_VERSION={full(short)}\nCEF_FILE_macosarm64={archive(full(short))}\n"


def at(text):
    return datetime.datetime.strptime(text, "%Y-%m-%d %H:%M").replace(tzinfo=datetime.timezone.utc)


def recorded(*shorts):
    return index([build for build in RECORDED if build[0].split("+")[0] in shorts])


class CheckCefPin(unittest.TestCase):
    def reasons(self, short, builds, now):
        """Which limits the pin is over."""
        found = cef.problems(pin(short), builds, at(now))
        return ["age" if "days old" in line else "behind" if "newer" in line else line for line in found]

    def test_a_pin_both_old_and_behind_is_red_for_both(self):
        self.assertEqual(self.reasons("156.0.15", index(RECORDED), "2026-12-23 10:00"), ["age", "behind"])

    def test_a_fresh_pin_is_green(self):
        self.assertEqual(self.reasons("156.0.35", index(RECORDED), "2026-12-23 10:00"), [])

    def test_age_limit(self):
        only = recorded("156.0.35")
        self.assertEqual(self.reasons("156.0.35", only, "2027-01-13 07:39"), [])
        self.assertEqual(self.reasons("156.0.35", only, "2027-01-14 07:39"), ["age"])

    def test_behind_limit(self):
        # .96 is a higher number than .88, not a higher string than .149
        for old, new, green, red in (
            ("156.0.28", "156.0.30", "2026-11-20 05:23", "2026-11-21 05:23"),
            ("156.0.30", "158.0.7", "2026-12-10 05:25", "2026-12-11 05:25"),
        ):
            builds = recorded(old, new)
            self.assertEqual(self.reasons(old, builds, green), [])
            self.assertEqual(self.reasons(old, builds, red), ["behind"])
        self.assertEqual(self.reasons("156.0.30", recorded("156.0.30", "156.0.35"), "2026-12-23 10:00")[-1], "behind")
        # the days count from the first newer build: the next release doesn't start them again
        self.assertEqual(self.reasons("156.0.28", recorded("156.0.28", "156.0.30", "158.0.7"), "2026-12-05 10:00"), ["behind"])

    def test_what_is_not_a_newer_build(self):
        # a beta
        self.assertEqual(self.reasons("156.0.35", recorded("156.0.35", "160.1.0"), "2027-01-10 00:00"), [])
        # the same Chromium, built again
        self.assertEqual(self.reasons("156.0.26", recorded("156.0.26", "156.0.28"), "2026-11-30 00:00"), [])
        # a later build of an older line
        self.assertEqual(self.reasons("154.0.33", recorded("154.0.33", "144.0.36"), "2026-10-20 00:00"), [])
        # a higher version built before the pinned one: it can't have later fixes
        self.assertEqual(self.reasons("156.0.35", recorded("156.0.35", "158.0.7"), "2026-12-23 10:00"), [])

    def test_a_pin_the_index_does_not_have_is_red(self):
        self.assertTrue(cef.problems(pin("156.0.35"), recorded("158.0.7"), at("2026-12-23 10:00")))
        # a new version over the old archive: the build would still fetch the old one
        edited = pin("156.0.15").replace("CEF_VERSION=" + full("156.0.15"), "CEF_VERSION=" + full("156.0.35"))
        self.assertTrue(cef.problems(edited, index(RECORDED), at("2026-12-23 10:00")))
        # the new pin below the old one: the build would still fetch the old one
        self.assertTrue(cef.problems(pin("156.0.15") + pin("156.0.35"), index(RECORDED), at("2026-12-23 10:00")))
        # a date still to come would never get old
        self.assertTrue(cef.problems(pin("156.0.35"), index(RECORDED), at("2026-12-01 00:00")))


class NoAnswer(unittest.TestCase):
    def run_main(self, body):
        """main()'s exit status and output; body: what the index answers, None for no answer."""
        with tempfile.TemporaryDirectory() as folder:
            answer = pathlib.Path(folder, "index.json")
            if body is not None:
                answer.write_text(body)
            before, cef.INDEX_URL = cef.INDEX_URL, answer.as_uri()
            out = io.StringIO()
            try:
                with contextlib.redirect_stdout(out):
                    return cef.main(), out.getvalue()
            finally:
                cef.INDEX_URL = before

    def test_no_index_is_red(self):
        for body in (None, "", "<html>busy</html>", "[]", "{}", '{"macosarm64": {"versions": []}}', '{"macosarm64": {"versions": [{}]}}'):
            status, out = self.run_main(body)
            self.assertEqual(status, 1, body)
            self.assertIn("check-cef-pin: FAILED", out)

    def test_main_reads_the_real_pin(self):
        version = next(line.split("=", 1)[1] for line in cef.PIN.read_text().splitlines() if line.startswith("CEF_VERSION="))
        now = datetime.datetime.now(datetime.timezone.utc)
        for days, status in ((1, 0), (31, 1)):
            date = (now - datetime.timedelta(days=days)).strftime("%Y-%m-%dT%H:%M:%S.%fZ")
            body = index([(version, "stable", date)])
            body["macosarm64"]["versions"][0]["files"][0]["name"] = next(
                line.split("=", 1)[1] for line in cef.PIN.read_text().splitlines() if line.startswith("CEF_FILE_macosarm64="))
            self.assertEqual(self.run_main(json.dumps(body))[0], status)


if __name__ == "__main__":
    unittest.main()
