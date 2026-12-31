"""Stage versioned release assets and validate the complete set before publishing."""
import argparse
import hashlib
import re
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FILES = {
    "macos-arm64": {"RD-arm64.dmg": ".dmg"},
    "macos-x86_64": {"RD-x86_64.dmg": ".dmg"},
    "linux-x86_64": {"RD-amd64.deb": ".deb"},
    "windows-x86_64": {"RD-windows-x86_64.zip": ".zip", "RD-Setup.exe": "-setup.exe"},
}


def version():
    cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    value = re.search(r'^version = "(\d+\.\d+\.\d+)"$', cargo, re.M)[1]
    return "v" + value


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=[*FILES, "verify", "check"])
    parser.add_argument("--tag", default=version())
    parser.add_argument("--output", type=Path, default=ROOT / "dist" / version())
    parser.add_argument("--portable-only", action="store_true", help="Windows ZIP without setup")
    args = parser.parse_args()
    if args.tag != version():
        parser.error("Tag must match Cargo.toml " + version())
    if args.target == "check":
        return
    out = args.output
    out.mkdir(parents=True, exist_ok=True)
    expected = set()
    for platform, files in FILES.items():
        for source, suffix in files.items():
            if args.portable_only and source == "RD-Setup.exe":
                continue
            name = f"RD-{args.tag}-{platform}{suffix}"
            expected.add(name)
            if args.target == platform:
                shutil.copyfile(ROOT / "dist" / source, out / name)
    if args.target != "verify":
        return
    actual = {p.name for p in out.iterdir()} - {"SHA256SUMS"}
    if actual != expected:
        parser.error(f"Unexpected or missing assets: {sorted(actual ^ expected)}")
    lines = []
    for name in sorted(expected):
        path = out / name
        if not path.is_file() or path.is_symlink() or not path.stat().st_size:
            parser.error(f"Invalid asset: {name}")
        lines.append(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {name}\n")
    (out / "SHA256SUMS").write_bytes("".join(lines).encode())


if __name__ == "__main__":
    main()
