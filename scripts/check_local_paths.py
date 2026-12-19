# SPDX-License-Identifier: Apache-2.0
"""Fail when a tracked file contains a path from someone's own computer (a home folder, a
Windows user folder, a cloud workspace). Such paths break for everyone else and can leak
names. Run by CI on every change:  python3 scripts/check_local_paths.py"""
import re, subprocess, sys

PATTERNS = [
    re.compile(r"/home/(?!runner\b|user\b|<)[A-Za-z0-9_.-]+/"),        # Linux home folders
    re.compile(r"/Users/(?!<|Shared\b)[A-Za-z0-9_.-]+/"),              # macOS home folders
    re.compile(r"[A-Za-z]:\\\\?Users\\\\?(?!<|Public\b|%)[A-Za-z0-9_.-]+", re.I),  # Windows user folders
    re.compile(r"/mnt/user-data/|/sessions/[a-z0-9-]{8,}/"),            # cloud work folders
]
SKIP_EXT = (".png", ".jpg", ".jpeg", ".gif", ".mp4", ".mp3", ".wav", ".glb", ".gz", ".ttf", ".pdf", ".exe", ".bin")
ALLOW = {"scripts/check_local_paths.py"}

bad = []
for f in subprocess.run(["git", "ls-files"], capture_output=True, text=True, check=True).stdout.split("\n"):
    if not f or f in ALLOW or f.lower().endswith(SKIP_EXT):
        continue
    try:
        text = open(f, encoding="utf-8").read()
    except (UnicodeDecodeError, FileNotFoundError, IsADirectoryError):
        continue
    for n, line in enumerate(text.splitlines(), 1):
        if any(p.search(line) for p in PATTERNS):
            bad.append(f"{f}:{n}: {line.strip()[:120]}")
if bad:
    print("Paths from a personal computer found (use a setting, an environment variable or a relative path):")
    print("\n".join(bad))
    sys.exit(1)
print("no local paths")
