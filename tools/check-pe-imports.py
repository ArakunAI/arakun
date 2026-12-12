#!/usr/bin/env python3
"""Lists the DLLs each Windows binary imports and fails if one is the Visual C++ runtime.

    python tools/check-pe-imports.py DIR_OR_FILE...

Looks at every .exe and .dll under the paths, reading the import table and the
delay-load table of the PE file; it needs no Windows tools, so it runs on any machine.

A Windows that has not installed the Visual C++ Redistributable (a fresh install has
none) cannot start a binary that imports VCRUNTIME140.dll, MSVCP140.dll or the
api-ms-win-crt-* forwarders of the Universal CRT. The release build links the C
runtime statically so none of them is needed; this check keeps it that way.
"""

import re
import struct
import sys
from pathlib import Path

# The Visual C++ runtime and the Universal CRT, by DLL name (lower case).
RUNTIME = re.compile(
    r"^(vcruntime\d.*|msvcp\d.*|msvcr\d.*|concrt\d.*|vccorlib\d.*|vcomp\d.*|ucrtbase.*|api-ms-win-crt-.*)\.dll$"
)


def sections(
    data: bytes, pe: int, optional_size: int, count: int
) -> list[tuple[int, int, int]]:
    """(virtual address, size in memory, offset in the file) of each section."""
    table = pe + 24 + optional_size
    out = []
    for i in range(count):
        _, vsize, vaddr, rawsize, rawptr = struct.unpack_from(
            "<8sIIII", data, table + 40 * i
        )
        out.append((vaddr, max(vsize, rawsize), rawptr))
    return out


def imports(path: Path) -> list[str]:
    """The DLLs the file imports at load time and, after a "(delay)" mark, on first use."""
    data = path.read_bytes()
    if data[:2] != b"MZ":
        raise ValueError("not a PE file")
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe : pe + 4] != b"PE\0\0":
        raise ValueError("not a PE file")
    count, optional_size = (
        struct.unpack_from("<H", data, pe + 6)[0],
        struct.unpack_from("<H", data, pe + 20)[0],
    )
    optional = pe + 24
    magic = struct.unpack_from("<H", data, optional)[0]
    if magic == 0x20B:  # PE32+
        image_base = struct.unpack_from("<Q", data, optional + 24)[0]
        directories = optional + 112
    elif magic == 0x10B:  # PE32
        image_base = struct.unpack_from("<I", data, optional + 28)[0]
        directories = optional + 96
    else:
        raise ValueError("unknown optional header")
    wanted = struct.unpack_from("<I", data, directories - 4)[0]
    secs = sections(data, pe, optional_size, count)

    def offset(rva: int) -> int:
        for vaddr, size, raw in secs:
            if vaddr <= rva < vaddr + size:
                return raw + rva - vaddr
        raise ValueError(f"RVA {rva:#x} is in no section")

    def name_at(rva: int) -> str:
        start = offset(rva)
        return data[start : data.index(b"\0", start)].decode("ascii", "replace")

    def directory(index: int) -> int:
        if index >= wanted:
            return 0
        return struct.unpack_from("<I", data, directories + 8 * index)[0]

    names = []
    rva = directory(1)  # import: 20 bytes each, Name at +12, ends with zeros
    if rva:
        at = offset(rva)
        while (name := struct.unpack_from("<I", data, at + 12)[0]) != 0:
            names.append(name_at(name))
            at += 20
    rva = directory(13)  # delay import: 32 bytes each, DllNameRVA at +4
    if rva:
        at = offset(rva)
        while True:
            attributes, name = struct.unpack_from("<II", data, at)
            if name == 0:
                break
            # Before VC 7 the fields are addresses, not RVAs.
            names.append(
                name_at(name if attributes & 1 else name - image_base) + " (delay)"
            )
            at += 32
    return names


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    files = []
    for arg in sys.argv[1:]:
        root = Path(arg)
        found = (
            [root]
            if root.is_file()
            else sorted(
                p for p in root.rglob("*") if p.suffix.lower() in (".exe", ".dll")
            )
        )
        files += found
    if not files:
        print("check-pe-imports: no .exe or .dll found", file=sys.stderr)
        return 2
    bad = 0
    for path in files:
        try:
            names = imports(path)
        except (ValueError, struct.error) as e:
            print(f"{path.name}: {e}", file=sys.stderr)
            bad += 1
            continue
        print(f"{path.name}:")
        for name in sorted(set(names), key=str.lower):
            flagged = RUNTIME.match(name.removesuffix(" (delay)").lower())
            bad += bool(flagged)
            print(f"    {name}{'   <-- C runtime DLL' if flagged else ''}")
    if bad:
        print(f"check-pe-imports: {bad} problem(s): see above", file=sys.stderr)
        return 1
    print(
        f"check-pe-imports: {len(files)} file(s), none imports the Visual C++ runtime"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
