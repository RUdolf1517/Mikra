"""Publish a verified macOS asset to the Mikra tap from the release job."""
import base64
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

FORMULA = "repos/RUdolf1517/homebrew-mikra/contents/Formula/mikra.rb"
DOWNLOAD = "https://github.com/RUdolf1517/Mikra/releases/download"


def update(formula, tag, dist):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError("Expected a stable vX.Y.Z release")
    name = f"mikra-{tag}-macos-arm64.tar.gz"
    digest = hashlib.sha256((dist / name).read_bytes()).hexdigest()
    lines = (dist / "SHA256SUMS").read_text().splitlines()
    if [line.split() for line in lines if line.endswith(" " + name)] != [[digest, name]]:
        raise ValueError("Missing or incorrect macOS archive checksum")
    version = tag[1:]
    current = re.findall(r'^  version "([0-9]+\.[0-9]+\.[0-9]+)"$', formula, re.M)
    if len(current) != 1:
        raise ValueError("Expected a single stable formula version")
    if tuple(map(int, current[0].split("."))) > tuple(map(int, version.split("."))):
        print("Tap already has a newer release")
        return formula
    fields = {"url": f"{DOWNLOAD}/{tag}/{name}", "version": version, "sha256": digest}
    for key, value in fields.items():
        formula, count = re.subn(rf'^  {key} "[^"\n]+"$', f'  {key} "{value}"', formula, flags=re.M)
        if count != 1:
            raise ValueError(f"Expected one top-level {key} in the formula")
    return formula


def publish(tag, dist):
    info = json.loads(subprocess.check_output(["gh", "api", FORMULA]))
    original = base64.b64decode(info["content"]).decode()
    updated = update(original, tag, dist)
    if updated == original:
        return
    # GitHub rejects the PUT if a maintainer edited the formula since our GET.
    data = {"sha": info["sha"], "message": f"Update Mikra to {tag}",
            "content": base64.b64encode(updated.encode()).decode()}
    subprocess.run(["gh", "api", "--method", "PUT", FORMULA, "--input", "-", "--silent"],
                   input=json.dumps(data).encode(), check=True)


if __name__ == "__main__":
    publish(sys.argv[1], Path(sys.argv[2]))
