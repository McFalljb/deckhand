#!/usr/bin/env python3
"""The pinned Chromium (vendor/cef/VERSION) is fresh: browser tabs open any site with it. Fails when
the pinned build is over 30 days old, or when a newer stable build has been out for over 7 days.
CEF's index doesn't say what a build fixes, so a higher Chromium version counts as having security
fixes. Dates are the index's, so editing the pin doesn't make it younger. No answer from the index
fails too. .github/workflows/cef-pin.yml runs it every week. How to update: docs/BROWSER.md 1.6.

Usage: scripts/check-cef-pin.py   (exit 1 and one line per problem)
"""
import datetime
import json
import pathlib
import sys
import urllib.request

PIN = pathlib.Path(__file__).resolve().parent.parent / "vendor" / "cef" / "VERSION"
INDEX_URL = "https://cef-builds.spotifycdn.com/index.json"
INDEX_MAX_BYTES = 100 * 1000 * 1000  # it was 11 MB in December 2026
ARCH = "macosarm64"
MAX_AGE = datetime.timedelta(days=30)
MAX_BEHIND = datetime.timedelta(days=7)


def stable_builds(index):
    """(CEF version, Chromium version as numbers, archive's name, its date) of each stable build we could pin."""
    builds = []
    for version in index[ARCH]["versions"]:
        for file in version["files"]:
            if version["channel"] == "stable" and file["type"] == "minimal":
                chromium = tuple(int(n) for n in version["chromium_version"].split("."))
                date = datetime.datetime.strptime(file["last_modified"], "%Y-%m-%dT%H:%M:%S.%fZ")
                builds.append((version["cef_version"], chromium, file["name"], date.replace(tzinfo=datetime.timezone.utc)))
    return builds


def problems(pin_text, index, now):
    lines = [line.split("=", 1) for line in pin_text.splitlines() if "=" in line and not line.startswith("#")]
    pin = dict(lines)
    if len(pin) != len(lines):  # fetch-cef.sh takes the first of two, dict() the last
        return ["vendor/cef/VERSION names a key twice"]
    version, archive = pin["CEF_VERSION"], pin[f"CEF_FILE_{ARCH}"]
    builds = stable_builds(index)
    pinned = [build for build in builds if build[0] == version and build[2] == archive]
    if not pinned:
        return [f"the index has no stable build {version} with the archive {archive}"]
    _, chromium, _, date = pinned[0]
    if date > now:
        return [f"the index dates {version} in the future ({date:%Y-%m-%d})"]
    found = []
    if now - date > MAX_AGE:
        found.append(f"{version} is {(now - date).days} days old (built {date:%Y-%m-%d}, limit {MAX_AGE.days})")
    newer = sorted((build for build in builds if build[1] > chromium and build[3] > date), key=lambda build: build[3])
    if newer and now - newer[0][3] > MAX_BEHIND:
        found.append(f"{version} has had a newer stable build for {(now - newer[0][3]).days} days (limit {MAX_BEHIND.days}); "
                     f"the latest is {newer[-1][0]} (built {newer[-1][3]:%Y-%m-%d})")
    return found


def main():
    try:
        with urllib.request.urlopen(INDEX_URL, timeout=60) as answer:
            index = json.loads(answer.read(INDEX_MAX_BYTES))
        found = problems(PIN.read_text(encoding="utf-8"), index, datetime.datetime.now(datetime.timezone.utc))
    except (OSError, ValueError, KeyError, TypeError) as e:
        found = [f"can't compare the pin with {INDEX_URL}: {type(e).__name__}: {e}"]
    for problem in found:
        print(f"check-cef-pin: FAILED: {problem}")
    if not found:
        print("check-cef-pin: ok")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
