#!/usr/bin/env python3
"""Does a Windows program carry an icon (D133)? Exit 0 if the .exe's resources
hold an icon group (RT_GROUP_ICON) and icons (RT_ICON), 1 if not.

    python3 scripts/lib/pe-icon.py tapkvm-client.exe

CI runs it on the release's Windows builds: an .exe built without its icon shows
a blank one in Explorer, the task bar and the Start menu. Standard library only.
"""
import struct
import sys

RT_ICON, RT_GROUP_ICON = 3, 14


def resource_types(data: bytes) -> set:
    if data[:2] != b"MZ":
        raise ValueError("not a Windows program (no MZ header)")
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("not a Windows program (no PE header)")
    sections, opt_size = struct.unpack_from("<H", data, pe + 6)[0], struct.unpack_from("<H", data, pe + 20)[0]
    opt = pe + 24
    magic = struct.unpack_from("<H", data, opt)[0]
    dirs = opt + (112 if magic == 0x20B else 96)  # PE32+ or PE32
    rva, size = struct.unpack_from("<II", data, dirs + 2 * 8)  # entry 2: resources
    if not rva or not size:
        return set()
    table = opt + opt_size
    for i in range(sections):
        s = table + 40 * i
        vsize, vaddr, _, raw = struct.unpack_from("<IIII", data, s + 8)
        if vaddr <= rva < vaddr + max(vsize, 1):
            root = raw + (rva - vaddr)
            named, ids = struct.unpack_from("<HH", data, root + 12)
            types = set()
            for e in range(named, named + ids):
                name = struct.unpack_from("<I", data, root + 16 + 8 * e)[0]
                types.add(name & 0xFFFF)
            return types
    raise ValueError("the resource table is in no section")


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    path = sys.argv[1]
    try:
        with open(path, "rb") as f:
            types = resource_types(f.read())
    except (OSError, ValueError, struct.error) as e:
        print(f"{path}: {e}", file=sys.stderr)
        return 2
    if RT_GROUP_ICON in types and RT_ICON in types:
        print(f"{path}: has its icon")
        return 0
    print(f"{path}: no icon in its resources (types {sorted(types)})", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
