# SPDX-License-Identifier: Apache-2.0
"""Fail when an access token, key or secret file is in the repository. Run by CI on every change.

    python3 scripts/check_secrets.py            # tracked files as they are now
    python3 scripts/check_secrets.py --history  # every line ever added, in every commit

A key that was committed once stays in the history even after the file is fixed, so CI runs
--history. Only real-looking values are reported: a rule that *describes* a key (a regular
expression such as  nvapi-[A-Za-z0-9_-]{8,}  that hides keys in reports) is not a key. A line
that must keep a key-like example can end with the comment  secret-scan: allow
/ Depoda erişim anahtarı ya da gizli dosya olmamalı; anahtar bir kez commit'lenirse geçmişte kalır."""
import re, subprocess, sys

# Each pattern matches only the characters a real value can contain, so a regular expression
# or a placeholder that describes the shape of a key does not match.
PATTERNS = {
    "Mapillary token": r"\bMLY\|\d{6,}\|[0-9a-fA-F]{20,}",
    "GitHub token": r"\b(?:gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{40,})",
    "NVIDIA API key": r"\bnvapi-[A-Za-z0-9_-]{20,}",
    "OpenAI-style key": r"\bsk-(?:proj-|ant-)?[A-Za-z0-9_-]{20,}",
    "Google API key": r"\bAIza[0-9A-Za-z_-]{35}\b",
    "AWS access key": r"\bAKIA[0-9A-Z]{16}\b",
    "Slack token": r"\bxox[baprs]-[A-Za-z0-9-]{10,}",
    "Telegram bot token": r"\b\d{8,10}:AA[A-Za-z0-9_-]{30,}",
    "Hugging Face token": r"\bhf_[A-Za-z0-9]{30,}",
    "private key": r"-----BEGIN [A-Z ]*PRIVATE KEY-----",
    # name = "value" with a long literal value
    "secret value": r"""(?i)\b(?:api[_-]?key|access[_-]?token|auth[_-]?token|client[_-]?secret|secret[_-]?key|password|passwd)\b["']?\s*[:=]\s*["']([A-Za-z0-9_\-./+=|]{16,})["']""",
}
PATTERNS = {k: re.compile(v) for k, v in PATTERNS.items()}
# values that are clearly not real
PLACEHOLDER = re.compile(r"(?i)example|placeholder|dummy|changeme|your[_-]|xxxx|test|fake|sample|redacted|<|\.\.\.")
# files that must never be committed, whatever their content
SECRET_FILES = re.compile(r"(?:^|/)(?:\.env(?:\.[^/]*)?|mapillary_token\.txt|[^/]*\.(?:pem|p12|pfx|key)|id_(?:rsa|ed25519|ecdsa))$")
SECRET_FILES_OK = re.compile(r"\.env\.(?:example|sample|template)$")
SKIP_EXT = (".png", ".jpg", ".jpeg", ".gif", ".mp4", ".mp3", ".wav", ".glb", ".gz", ".ttf", ".pdf", ".exe", ".bin", ".npy", ".npz")
ALLOW_FILES = {"scripts/check_secrets.py"}


def findings(path, line):
    if path in ALLOW_FILES or path.lower().endswith(SKIP_EXT) or "secret-scan: allow" in line:
        return []
    out = []
    for name, p in PATTERNS.items():
        for m in p.finditer(line):
            value = m.group(m.lastindex or 0)
            if name == "secret value" and PLACEHOLDER.search(value):
                continue
            out.append(name)
    return out


def git(*args):
    return subprocess.run(["git", *args], capture_output=True, text=True, check=True, errors="replace").stdout


def scan_tree():
    bad = []
    for f in git("ls-files").split("\n"):
        if not f:
            continue
        if SECRET_FILES.search(f) and not SECRET_FILES_OK.search(f):
            bad.append(f"{f}: file that holds secrets must not be committed")
            continue
        try:
            text = open(f, encoding="utf-8").read()
        except (UnicodeDecodeError, FileNotFoundError, IsADirectoryError):
            continue
        for n, line in enumerate(text.splitlines(), 1):
            for name in findings(f, line):
                bad.append(f"{f}:{n}: {name}")
    return bad


def scan_history():
    bad, commit, path = [], "", ""
    log = git("log", "--all", "-p", "--no-color", "--no-ext-diff", "--format=@@COMMIT %h")
    for line in log.split("\n"):
        if line.startswith("@@COMMIT "):
            commit = line[9:]
        elif line.startswith("+++ b/"):
            path = line[6:]
            if SECRET_FILES.search(path) and not SECRET_FILES_OK.search(path):
                bad.append(f"{commit} {path}: file that holds secrets was committed")
        elif line.startswith("+") and not line.startswith("+++"):
            for name in findings(path, line[1:]):
                bad.append(f"{commit} {path}: {name}")
    return sorted(set(bad))


bad = scan_history() if "--history" in sys.argv[1:] else scan_tree()
if bad:
    # the value itself is never printed, so the CI log does not leak it again
    print("Possible secrets found (move them to an environment variable or a file outside the repository,")
    print("then revoke the key: removing it from the file does not remove it from the history):")
    print("\n".join(bad))
    sys.exit(1)
print("no secrets" + (" in the history" if "--history" in sys.argv[1:] else ""))
