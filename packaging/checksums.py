"""Write a manifest for the installable artifacts in dist/."""
from hashlib import sha256
from pathlib import Path

dist = Path(__file__).resolve().parents[1] / "dist"
packages = sorted(p for p in dist.glob("RD-*") if p.is_file() and p.suffix in {
    ".dmg", ".deb", ".exe", ".zip"
})
if not packages:
    raise SystemExit("No RD packages")
with (dist / "SHA256SUMS").open("w", encoding="utf-8", newline="\n") as manifest:
    for package in packages:
        digest = sha256()
        with package.open("rb") as source:
            for block in iter(lambda: source.read(1024 * 1024), b""):
                digest.update(block)
        print(digest.hexdigest(), " " + package.name, file=manifest)
