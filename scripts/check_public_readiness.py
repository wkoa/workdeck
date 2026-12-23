#!/usr/bin/env python3
"""Verify that Workdeck is clean and safe for public MIT OR Apache-2.0 release."""

from __future__ import annotations

import os
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent

REQUIRED_FILES = [
    "AGENTS.md",
    "Cargo.toml",
    "CONTRIBUTING.md",
    "LICENSE-APACHE",
    "LICENSE-MIT",
    "README.md",
    "SECURITY.md",
    "deny.toml",
    ".gitattributes",
    "scripts/check_leaks.py",
    "scripts/check_licenses.py",
]

HISTORY_PATTERNS: list[tuple[str, re.Pattern[str]]] = [
    ("private-key-pem", re.compile(r"-----BEGIN (?:RSA |EC |OPENSSH |PGP )?PRIVATE KEY-----")),
    ("github-token", re.compile(r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b")),
    ("aws-access-key", re.compile(r"\bAKIA[0-9A-Z]{16}\b")),
    ("agpl-license-header", re.compile(r"GNU AFFERO GENERAL PUBLIC LICENSE", re.IGNORECASE)),
    ("gpl-license-header", re.compile(r"GNU GENERAL PUBLIC LICENSE", re.IGNORECASE)),
    ("lgpl-license-header", re.compile(r"GNU LESSER GENERAL PUBLIC LICENSE", re.IGNORECASE)),
    (
        "rfc1918-private-ip",
        re.compile(
            r"\b(?:192\.168\.\d{1,3}\.\d{1,3}|10\.\d{1,3}\.\d{1,3}\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01])\.\d{1,3}\.\d{1,3})\b"
        ),
    ),
]

DEFAULT_EMAIL_RE = re.compile(
    r"^(?:(?:\d+\+)?[A-Za-z0-9._%+\[\]-]+@users\.noreply\.github\.com|noreply@github\.com)$"
)

SKIP_DIFF_PATHS = {
    "scripts/check_leaks.py",
    "scripts/check_licenses.py",
    "scripts/check_public_readiness.py",
    "LICENSE-MIT",
    "LICENSE-APACHE",
    "deny.toml",
}


def load_extra_patterns() -> list[tuple[str, re.Pattern[str]]]:
    raw = os.environ.get("WORKDECK_EXTRA_DENY_PATTERNS", "").strip()
    if not raw:
        return []
    out: list[tuple[str, re.Pattern[str]]] = []
    for idx, line in enumerate(raw.splitlines(), start=1):
        expr = line.strip()
        if expr and not expr.startswith("#"):
            out.append((f"extra-rule-{idx}", re.compile(expr, re.IGNORECASE)))
    return out


def run_git(*args: str) -> str:
    proc = subprocess.run(
        ["git", *args],
        cwd=ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=True,
    )
    return proc.stdout


def has_commits() -> bool:
    if not (ROOT / ".git").exists():
        return False
    proc = subprocess.run(
        ["git", "rev-parse", "--verify", "HEAD"],
        cwd=ROOT,
        capture_output=True,
    )
    return proc.returncode == 0


def check_required_files() -> list[str]:
    return [
        f"missing required governance file: {rel}"
        for rel in REQUIRED_FILES
        if not (ROOT / rel).is_file()
    ]


def check_commit_emails() -> list[str]:
    if not has_commits():
        return []
    email_re_str = os.environ.get("WORKDECK_ALLOWED_EMAIL_REGEX", "").strip()
    email_re = re.compile(email_re_str) if email_re_str else DEFAULT_EMAIL_RE
    raw = run_git("log", "--all", "--format=%H %ae%n%H %ce")
    issues: list[str] = []
    seen: set[tuple[str, str]] = set()
    for line in raw.splitlines():
        parts = line.strip().split(" ", 1)
        if len(parts) != 2:
            continue
        sha, email = parts
        key = (sha[:8], email)
        if key in seen:
            continue
        seen.add(key)
        if not email_re.match(email):
            issues.append(f"commit {sha[:8]} uses non-noreply email '{email}'")
    return issues


def check_commit_messages(rules: list[tuple[str, re.Pattern[str]]]) -> list[str]:
    if not has_commits():
        return []
    raw = run_git("log", "--all", "--format=%x1e%H%n%B")
    issues: list[str] = []
    for record in raw.split("\x1e"):
        record = record.strip()
        if not record:
            continue
        lines = record.splitlines()
        sha = lines[0][:8]
        for body_line in lines[1:]:
            for rule_name, pattern in rules:
                if pattern.search(body_line):
                    issues.append(f"commit message {sha}: matched rule '{rule_name}'")
    return issues


def check_git_history(rules: list[tuple[str, re.Pattern[str]]]) -> list[str]:
    if not has_commits():
        return []
    diff = run_git("log", "--all", "-p", "--no-color")
    current_commit = "unknown"
    current_path = ""
    issues: list[str] = []
    for line in diff.splitlines():
        if line.startswith("commit "):
            current_commit = line.split(" ", 1)[1][:8]
            current_path = ""
            continue
        if line.startswith("+++ b/"):
            current_path = line[6:]
            continue
        if not line.startswith("+") or line.startswith("+++"):
            continue
        if current_path in SKIP_DIFF_PATHS:
            continue
        added = line[1:]
        for rule_name, pattern in rules:
            if pattern.search(added):
                issues.append(
                    f"history {current_commit} ({current_path}): matched rule '{rule_name}'"
                )
    return issues


def main() -> int:
    rules = HISTORY_PATTERNS + load_extra_patterns()
    issues = check_required_files()
    issues.extend(check_commit_emails())
    issues.extend(check_commit_messages(rules))
    issues.extend(check_git_history(rules))
    if issues:
        print("Public-readiness check FAILED:", file=sys.stderr)
        for item in issues:
            print(f"  - {item}", file=sys.stderr)
        return 1
    print("Public-readiness check passed (governance, emails, messages, full git history clean).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
