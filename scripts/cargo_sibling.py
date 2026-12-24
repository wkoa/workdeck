"""Build against the exact pinned commit in a sibling Trestle checkout.

Use e.g. python3 scripts/cargo_sibling.py test --locked --workspace
before publishing an upstream revision. No git or Cargo configuration is persisted.
"""
from __future__ import annotations

import os
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
UPSTREAM = "https://github.com/wkoa/trestle.git"


def main() -> int:
    local = pathlib.Path(os.environ.get("TRESTLE_CHECKOUT", ROOT.parent / "Trestle")).resolve()
    if not local.is_dir():
        raise SystemExit("Set TRESTLE_CHECKOUT to the local Trestle checkout.")
    manifest = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    revisions = set(re.findall(r'git = "' + re.escape(UPSTREAM) + r'", rev = "([a-f0-9]{40})"', manifest))
    if len(revisions) != 1:
        raise SystemExit("Expected a single, exact Trestle revision in Cargo.toml.")
    revision = revisions.pop()
    subprocess.run(["git", "-C", str(local), "cat-file", "-e", revision + "^{commit}"], check=True)
    env = os.environ.copy()
    index = int(env.get("GIT_CONFIG_COUNT", "0"))
    env.update({
        "CARGO_NET_GIT_FETCH_WITH_CLI": "true",
        "GIT_CONFIG_COUNT": str(index + 1),
        f"GIT_CONFIG_KEY_{index}": f"url.{local.as_uri()}.insteadOf",
        f"GIT_CONFIG_VALUE_{index}": UPSTREAM,
    })
    args = sys.argv[1:] or ["check", "--workspace", "--locked"]
    return subprocess.run(["cargo", *args], env=env, cwd=ROOT).returncode


if __name__ == "__main__":
    sys.exit(main())
