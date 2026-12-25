#!/usr/bin/env python3
"""Publish all 4 Workdeck workspace crates to crates.io in topological order.

Prerequisite: Publish `wkoa/trestle` crates (`1.0.0`) to crates.io first.

Usage:
  python3 scripts/publish_crates.py             # Dry-run plan
  python3 scripts/publish_crates.py --execute   # Publish to crates.io (requires `cargo login` or CARGO_REGISTRY_TOKEN)
"""

from __future__ import annotations

import argparse
import datetime
import email.utils
import pathlib
import re
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent

PUBLISH_ORDER = [
    "workdeck-storage",
    "workdeck-core",
    "workdeck-android-core",
    "workdeck-server",
]

WEB_FILES = ("index.html", "styles.css", "app.js", "personal.js", "personal.css", "settings.js", "agent_thread.js", "manifest.webmanifest", "icon.svg")
OPTIONAL_WEB_FILES = ("sw.js",)


def is_published(crate: str, version: str = "1.0.0") -> bool:
    req = urllib.request.Request(
        f"https://crates.io/api/v1/crates/{crate}/{version}",
        headers={"User-Agent": "workdeck-publish (https://github.com/wkoa/workdeck)"},
    )
    try:
        with urllib.request.urlopen(req, timeout=10) as resp:
            return resp.status == 200
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return False
        raise


RATE_LIMIT_RE = re.compile(r"Please try again after ([A-Za-z0-9,: +\-]+GMT)")


def parse_retry_wait_secs(stderr: str) -> int | None:
    match = RATE_LIMIT_RE.search(stderr)
    if not match:
        return None
    try:
        dt = email.utils.parsedate_to_datetime(match.group(1).strip())
        now = datetime.datetime.now(datetime.timezone.utc)
        delta = int((dt - now).total_seconds()) + 8
        return max(15, min(delta, 1800))
    except Exception:
        return 610


def publish_with_retry(crate: str, extra_args: list[str], auto_wait_rate_limit: bool) -> int:
    while True:
        proc = subprocess.run(
            ["cargo", "publish", "-p", crate, *extra_args],
            cwd=ROOT,
            capture_output=True,
            text=True,
        )
        if proc.stdout:
            print(proc.stdout, end="")
        if proc.stderr:
            print(proc.stderr, end="", file=sys.stderr)
        if proc.returncode == 0:
            return 0
        combined = f"{proc.stdout}\n{proc.stderr}"
        if "already exists on crates.io" in combined:
            print(f"{crate} already exists on crates.io — continuing.")
            return 0
        if "429 Too Many Requests" in combined or "published too many" in combined:
            wait_secs = parse_retry_wait_secs(combined) or 610
            if not auto_wait_rate_limit:
                print(
                    f"crates.io new-crate rate limit hit for {crate}; re-run in ~{wait_secs}s.",
                    file=sys.stderr,
                )
                return proc.returncode
            print(f"crates.io rate limit reached for {crate}; waiting {wait_secs}s before retrying...")
            time.sleep(wait_secs)
            continue
        return proc.returncode


def main() -> int:
    parser = argparse.ArgumentParser(description="Publish Workdeck workspace crates to crates.io in DAG order.")
    parser.add_argument("--execute", action="store_true", help="Actually publish crates to crates.io.")
    parser.add_argument("--version", default="1.0.0", help="Expected crate version to skip if already published.")
    parser.add_argument("--delay", type=int, default=25, help="Seconds to wait between publishes for crates.io index propagation.")
    parser.add_argument("--no-wait-rate-limit", action="store_true", help="Exit immediately on crates.io 429 instead of waiting.")
    args = parser.parse_args()

    print(f"Workdeck crates.io publish plan ({len(PUBLISH_ORDER)} crates, execute={args.execute}):")
    for idx, crate in enumerate(PUBLISH_ORDER, start=1):
        print(f"  {idx:02d}. {crate}")

    if not args.execute:
        print("\nDry-run only. Ensure `wkoa/trestle` crates (1.0.0) are published first, authenticate via `cargo login`, then run with `--execute`.")
        return 0

    staged_dir = ROOT / "crates" / "workdeck-server" / "assets" / "web"
    try:
        for idx, crate in enumerate(PUBLISH_ORDER, start=1):
            if is_published(crate, args.version):
                print(f"[{idx:02d}/{len(PUBLISH_ORDER)}] {crate} v{args.version} already on crates.io — skipping.")
                continue
            extra_args: list[str] = []
            if crate == "workdeck-server":
                staged_dir.mkdir(parents=True, exist_ok=True)
                for fname in WEB_FILES:
                    shutil.copy2(ROOT / "web" / fname, staged_dir / fname)
                for fname in OPTIONAL_WEB_FILES:
                    optional_src = ROOT / "web" / fname
                    if optional_src.is_file():
                        shutil.copy2(optional_src, staged_dir / fname)
                extra_args.append("--allow-dirty")
            print(f"\n[{idx:02d}/{len(PUBLISH_ORDER)}] Publishing {crate}...")
            rc = publish_with_retry(crate, extra_args, auto_wait_rate_limit=not args.no_wait_rate_limit)
            if rc != 0:
                print(f"Publish failed for {crate} (exit {rc}).", file=sys.stderr)
                return rc
            if idx < len(PUBLISH_ORDER):
                print(f"Waiting {args.delay}s for crates.io sparse index propagation...")
                time.sleep(args.delay)
    finally:
        if staged_dir.parent.exists():
            shutil.rmtree(staged_dir.parent, ignore_errors=True)

    print("\nAll Workdeck crates published successfully!")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
