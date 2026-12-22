#!/usr/bin/env python3
"""Builds packaging/fl-modman.res, the Windows icon resource linked into fl-modman-gui.exe
(crates/fl-gui/build.rs), from packaging/fl-modman.png. Run it after changing the PNG.

A .res file is a list of resources, each a 32-byte header and its data padded to 4 bytes,
after an empty first entry. The icon is one RT_ICON (3) per size, PNG-encoded (Windows Vista
and later read PNG icon images), and one RT_GROUP_ICON (14) listing them, id 1: the app icon.
Needs ImageMagick (`magick`) to make the smaller sizes.
"""
import struct
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC, OUT = ROOT / "packaging/fl-modman.png", ROOT / "packaging/fl-modman.res"
SIZES = [256, 64, 48, 32, 24, 16]
RT_ICON, RT_GROUP_ICON = 3, 14
LANG_EN_US = 0x0409
# Memory flags rc.exe writes: MOVEABLE | DISCARDABLE | PURE (0x1010 icons, 0x1030 the group).
FLAGS_ICON, FLAGS_GROUP = 0x1010, 0x1030


def png(size: int) -> bytes:
    # The source PNG is 256 px: its own bytes go in, so a test can tell the .res from a stale one.
    if size == SIZES[0]:
        return SRC.read_bytes()
    cmd = ["magick", str(SRC), "-resize", f"{size}x{size}", "-strip", "PNG32:-"]
    return subprocess.run(cmd, check=True, capture_output=True).stdout


def entry(rtype: int, rid: int, flags: int, data: bytes) -> bytes:
    header = struct.pack(
        "<IIHHHHIHHII", len(data), 32, 0xFFFF, rtype, 0xFFFF, rid, 0, flags, LANG_EN_US, 0, 0
    )
    return header + data + b"\0" * (-len(data) % 4)


def main() -> None:
    images = [png(s) for s in SIZES]
    out = entry(0, 0, 0, b"")
    group = struct.pack("<HHH", 0, 1, len(images))
    for i, (size, data) in enumerate(zip(SIZES, images), start=1):
        out += entry(RT_ICON, i, FLAGS_ICON, data)
        # In an icon directory a width or height of 0 means 256.
        side = 0 if size >= 256 else size
        group += struct.pack("<BBBBHHIH", side, side, 0, 0, 1, 32, len(data), i)
    out += entry(RT_GROUP_ICON, 1, FLAGS_GROUP, group)
    OUT.write_bytes(out)
    print(f"{OUT.relative_to(ROOT)}: {len(out)} bytes, sizes {SIZES}", file=sys.stderr)


if __name__ == "__main__":
    main()
