#!/usr/bin/env python3
"""Publish all 4 Workdeck workspace crates to crates.io in topological order.

Prerequisite: Publish `wkoa/trestle` crates (`0.1.0`) to crates.io first.

Usage:
  python3 scripts/publish_crates.py             # Dry-run plan
  python3 scripts/publish_crates.py --execute   # Publish to crates.io (requires `cargo login` or CARGO_REGISTRY_TOKEN)
"""

from __future__ import annotations

import argparse
import pathlib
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

WEB_FILES = ("index.html", "styles.css", "app.js", "manifest.webmanifest", "icon.svg")


def is_published(crate: str, version: str = "0.5.0") -> bool:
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


def main() -> int:
    parser = argparse.ArgumentParser(description="Publish Workdeck workspace crates to crates.io in DAG order.")
    parser.add_argument("--execute", action="store_true", help="Actually publish crates to crates.io.")
    parser.add_argument("--version", default="0.5.0", help="Expected crate version to skip if already published.")
    parser.add_argument("--delay", type=int, default=25, help="Seconds to wait between publishes for crates.io index propagation.")
    args = parser.parse_args()

    print(f"Workdeck crates.io publish plan ({len(PUBLISH_ORDER)} crates, execute={args.execute}):")
    for idx, crate in enumerate(PUBLISH_ORDER, start=1):
        print(f"  {idx:02d}. {crate}")

    if not args.execute:
        print("\nDry-run only. Ensure `wkoa/trestle` crates (0.1.0) are published first, authenticate via `cargo login`, then run with `--execute`.")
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
                extra_args.append("--allow-dirty")
            print(f"\n[{idx:02d}/{len(PUBLISH_ORDER)}] Publishing {crate}...")
            proc = subprocess.run(["cargo", "publish", "-p", crate, *extra_args], cwd=ROOT)
            if proc.returncode != 0:
                print(f"Publish failed for {crate} (exit {proc.returncode}).", file=sys.stderr)
                return proc.returncode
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
