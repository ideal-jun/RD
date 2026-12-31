"""Package a standalone Windows GUI executable, checking the PE and RD icon."""
from pathlib import Path
import struct
import sys
from zipfile import ZipFile, ZIP_DEFLATED


def package(executable):
    root = Path(__file__).resolve().parents[2]
    image = executable.read_bytes()
    pe = struct.unpack_from("<I", image, 0x3C)[0]
    if image[:2] != b"MZ" or image[pe:pe+4] != b"PE\0\0":
        raise ValueError("Expected a PE executable")
    machine = struct.unpack_from("<H", image, pe+4)[0]
    arch = {0x8664: "x86_64", 0xAA64: "arm64"}[machine]
    if struct.unpack_from("<H", image, pe+24+68)[0] != 2:
        raise ValueError("Expected Windows GUI subsystem")
    icon = (root / "assets/RD.ico").read_bytes()
    count = struct.unpack_from("<H", icon, 4)[0]
    for i in range(count):
        size, offset = struct.unpack_from("<II", icon, 6 + 16*i + 8)
        if icon[offset:offset+size] not in image:
            raise ValueError(f"Missing RD icon image {i}")
    dest = root / "dist" / f"RD-windows-{arch}.zip"
    dest.parent.mkdir(exist_ok=True)
    with ZipFile(dest, "w", compression=ZIP_DEFLATED, compresslevel=9) as archive:
        archive.writestr("RD.exe", image)
    with ZipFile(dest) as archive:
        if archive.read("RD.exe") != image:
            raise ValueError("Portable executable differs from the input")
    print(f"Verified {dest.name} with {count} icon sizes")


if __name__ == "__main__":
    package(Path(sys.argv[1]))
