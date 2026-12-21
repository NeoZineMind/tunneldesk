"""Stage the five platform builds and their updater feeds before publishing."""
import base64
import hashlib
import json
import os
import re
import shutil
import tarfile
from datetime import datetime, timezone
from pathlib import Path

source = Path("dist-artifacts")
output = Path("release-assets")
tag = os.environ["GITHUB_REF_NAME"]
repo = os.environ["GITHUB_REPOSITORY"]
if not re.fullmatch(r"v\d+\.\d+\.\d+", tag):
    raise SystemExit(f"Expected a stable version tag, got {tag}")
output.mkdir()
platforms = {}


def stage(directory, suffix, name):
    files = [p for p in (source / directory).rglob("*") if p.is_file() and p.name.endswith(suffix)]
    if len(files) != 1 or not files[0].stat().st_size:
        raise SystemExit(f"Expected exactly one non-empty {suffix} in {directory}")
    return Path(shutil.copyfile(files[0], output / name))


def signed(directory, suffix, name, targets):
    path = stage(directory, suffix, name)
    signature = stage(directory, suffix + ".sig", name + ".sig").read_text().strip()
    if not base64.b64decode(signature, validate=True):
        raise SystemExit(f"Empty signature for {name}")
    for target in targets:
        platforms[target] = {
            "signature": signature,
            "url": f"https://github.com/{repo}/releases/download/{tag}/{name}",
        }
    return path


for arch, cpu in [("x64", "x86_64"), ("arm64", "aarch64")]:
    directory = f"cpui-windows-{arch}"
    prefix = f"tunneldesk-{tag}-windows-{arch}"
    target = f"windows-{cpu}"
    stage(directory, prefix + "-portable.zip", prefix + "-portable.zip")
    setup = signed(directory, prefix + "-setup.exe", prefix + "-setup.exe", [target, target + "-nsis"])
    metadata = directory + ".json"
    envelope = json.loads(stage(directory, metadata, metadata).read_bytes())
    payload = json.loads(base64.b64decode(envelope["payload"], validate=True))
    if not envelope["signature"] or payload != {
        "product": "tunneldesk-cpui",
        "version": tag[1:],
        "arch": arch,
        "size": setup.stat().st_size,
        "sha256": hashlib.sha256(setup.read_bytes()).hexdigest(),
    }:
        raise SystemExit(f"Mismatched signed metadata in {metadata}")

for platform, target in [
    ("linux-x64", "linux-x86_64"),
    ("macos-x64", "darwin-x86_64"),
    ("macos-arm64", "darwin-aarch64"),
]:
    prefix = f"tunneldesk-{tag}-{platform}"
    binary = source / f"tunneldesk-{platform}-portable" / "tunneldesk"
    if not binary.stat().st_size:
        raise SystemExit(f"Empty executable for {platform}")
    binary.chmod(0o755)
    with tarfile.open(output / f"{prefix}-portable.tar.gz", "w:gz") as archive:
        archive.add(binary, arcname="tunneldesk")
    directory = f"tunneldesk-{platform}-installer"
    if platform == "linux-x64":
        signed(directory, ".deb", prefix + ".deb", [target + "-deb"])
        signed(directory, ".rpm", prefix + ".rpm", [target + "-rpm"])
        signed(directory, ".AppImage", prefix + ".AppImage", [target, target + "-appimage"])
    else:
        stage(directory, ".dmg", prefix + ".dmg")
        signed(directory, ".tar.gz", prefix + ".tar.gz", [target, target + "-app"])

latest = {
    "version": tag,
    "notes": f"https://github.com/{repo}/releases/tag/{tag}",
    "pub_date": datetime.now(timezone.utc).isoformat().replace("+00:00", "Z"),
    "platforms": platforms,
}
(output / "latest.json").write_text(json.dumps(latest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
assets = sorted(output.iterdir())
with (output / "SHA256SUMS.txt").open("w", encoding="ascii") as sums:
    for asset in assets:
        sums.write(f"{hashlib.sha256(asset.read_bytes()).hexdigest()}  {asset.name}\n")
