"""What a clean Windows PC would be missing to run the installer's files.

Usage: python tools/dll-audit.py <folder> [<folder> ...]

Reads the import table of every .exe, .dll and .pyd under the folders (a small PE reader,
no packages needed) and sorts each imported DLL into:

- in the bundle: a file of that name is where Windows will look for it. That is the
  importer's own folder, or anywhere in the same top-level folder when that folder holds a
  python.exe (Python adds its packages' folders to the DLL search: os.add_dll_directory);
- Windows: part of every Windows 10/11 install (System32, or an API set);
- missing: neither. These would fail on a clean PC; the Visual C++ runtime DLLs land here
  when a program needs them and the bundle does not carry them.

Exit code 0 when nothing is missing, 1 otherwise. Delay-loaded imports are listed too
(they only fail when called) but do not fail the check.
"""

from __future__ import annotations

import os
import struct
import sys
from pathlib import Path

# The Visual C++ runtime and other redistributables: present on many PCs because some other
# program installed them, but not part of Windows itself, so never counted as "Windows".
NOT_WINDOWS = {
    "vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "msvcp140_1.dll",
    "msvcp140_2.dll", "msvcp140_atomic_wait.dll", "msvcp140_codecvt_ids.dll",
    "vcomp140.dll", "concrt140.dll", "vccorlib140.dll", "mfc140.dll", "mfc140u.dll",
    "msvcr100.dll", "msvcr110.dll", "msvcr120.dll", "msvcp100.dll", "msvcp110.dll",
    "msvcp120.dll", "libiomp5md.dll", "cudart64_12.dll", "cublas64_12.dll", "cudnn64_9.dll",
}

SYSTEM32 = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32"


def imports(path: Path) -> tuple[set[str], set[str]]:
    """(imported DLL names, delay-loaded DLL names), lower case. Empty for non-PE files."""
    data = path.read_bytes()
    if data[:2] != b"MZ":
        return set(), set()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe:pe + 4] != b"PE\0\0":
        return set(), set()
    nsec = struct.unpack_from("<H", data, pe + 6)[0]
    opt_size = struct.unpack_from("<H", data, pe + 20)[0]
    opt = pe + 24
    magic = struct.unpack_from("<H", data, opt)[0]
    dd = opt + (112 if magic == 0x20B else 96)
    sections = []
    sec = opt + opt_size
    for i in range(nsec):
        o = sec + 40 * i
        vsize, va, rsize, raw = struct.unpack_from("<IIII", data, o + 8)
        sections.append((va, max(vsize, rsize), raw))

    def off(rva: int) -> int | None:
        for va, size, raw in sections:
            if va <= rva < va + size:
                return rva - va + raw
        return None

    def name_at(rva: int) -> str:
        o = off(rva)
        if o is None:
            return ""
        end = data.index(b"\0", o)
        return data[o:end].decode("ascii", "replace").lower()

    def table(index: int, entry: int, name_field: int) -> set[str]:
        rva, size = struct.unpack_from("<II", data, dd + 8 * index)
        out: set[str] = set()
        if not rva:
            return out
        o = off(rva)
        while o is not None and o + entry <= len(data):
            fields = data[o:o + entry]
            if fields == b"\0" * entry:
                break
            n = struct.unpack_from("<I", fields, name_field)[0]
            if n:
                out.add(name_at(n))
            o += entry
        return out

    return table(1, 20, 12), table(13, 32, 4)


def is_windows(name: str) -> bool:
    if name in NOT_WINDOWS:
        return False
    if name.startswith(("api-ms-win-", "ext-ms-")):
        return True
    return (SYSTEM32 / name).is_file()


def main() -> int:
    roots = [Path(a) for a in sys.argv[1:]]
    if not roots:
        print(__doc__)
        return 2
    files = [p for r in roots for p in r.rglob("*") if p.suffix.lower() in (".exe", ".dll", ".pyd")]

    def unit(p: Path) -> Path:
        """The folder whose DLLs `p` can see: a top-level Python folder, else its own."""
        for r in roots:
            try:
                rel = p.relative_to(r)
            except ValueError:
                continue
            top = r / rel.parts[0] if len(rel.parts) > 1 else r
            if (top / "python.exe").is_file():
                return top
        return p.parent

    seen: dict[Path, set[str]] = {}
    for p in files:
        seen.setdefault(unit(p), set()).add(p.name.lower())
    missing: dict[str, list[str]] = {}
    delayed: dict[str, list[str]] = {}
    windows: set[str] = set()
    for f in files:
        try:
            imp, delay = imports(f)
        except Exception as e:  # a damaged or unusual file: say so, do not stop
            print(f"could not read {f}: {e}")
            continue
        bundled = seen.get(unit(f), set())
        for dll in imp | delay:
            if dll in bundled:
                continue
            if is_windows(dll):
                windows.add(dll)
                continue
            target = missing if dll in imp else delayed
            target.setdefault(dll, []).append(str(f.relative_to(f.anchor)))
    print(f"{len(files)} program files read; {len(windows)} Windows DLLs used.")
    for dll, users in sorted(delayed.items()):
        print(f"delay-loaded, not on a clean PC: {dll} (by {len(users)} files, e.g. {users[0]})")
    if not missing:
        print("Nothing missing: every imported DLL is in the bundle or part of Windows.")
        return 0
    for dll, users in sorted(missing.items()):
        print(f"MISSING on a clean PC: {dll} (needed by {len(users)} files, e.g. {users[0]})")
    return 1


if __name__ == "__main__":
    sys.exit(main())
