"""Create the Ed25519-signed manifest from a verified RD release directory."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

from release import ROOT, version


def sign(out: Path, key: Path):
    tag = version()
    notes = ROOT / "docs" / "releases" / f"{tag}.md"
    assets = []
    for line in (out / "SHA256SUMS").read_text(encoding="utf-8").splitlines():
        digest, name = line.split("  ", 1)
        if not name.startswith(f"RD-{tag}-") or Path(name).name != name:
            raise ValueError(f"Unexpected asset name {name}")
        path = out / name
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"Invalid asset: {name}")
        with path.open("rb") as stream:
            actual = hashlib.file_digest(stream, "sha256").hexdigest()
        if actual != digest:
            raise ValueError(f"Asset changed: {name}")
        assets.append(dict(name=name, size=path.stat().st_size, sha256=digest))
    if not assets:
        raise ValueError("Empty asset list")
    manifest = dict(version=tag[1:], notes=notes.read_text(encoding="utf-8") if notes.exists() else "", assets=assets)
    data = json.dumps(manifest, ensure_ascii=False, separators=(",", ":")).encode()
    if len(data) > 128 * 1024:
        raise ValueError("Update manifest exceeds client limit")
    public = subprocess.check_output(["openssl", "pkey", "-in", key, "-pubout", "-outform", "DER"])
    # Ed25519 SubjectPublicKeyInfo header followed by the raw 32-byte public key.
    if public != bytes.fromhex("302a300506032b6570032100") + (ROOT / "crates/updater/release.pub").read_bytes():
        raise ValueError("Signing key does not match RD's embedded public key")
    target = out / "update.json"
    target.write_bytes(data)
    subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key,
                    "-in", target, "-out", out / "update.json.sig"], check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--key", type=Path)
    args = parser.parse_args()
    secret = os.environ.pop("RD_UPDATE_SIGNING_KEY", "")
    if args.key:
        sign(args.output, args.key)
    elif secret:
        with tempfile.TemporaryDirectory() as tmp:
            pem = Path(tmp) / "key.pem"
            pem.write_text(secret, encoding="ascii")
            sign(args.output, pem)
    else:
        parser.error("Provide --key or RD_UPDATE_SIGNING_KEY")
