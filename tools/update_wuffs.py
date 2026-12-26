#!/usr/bin/env python3
"""Writes src/wuffs.c: the decoders for PNG and JPEG from the release file of Wuffs.

    python3 tools/update_wuffs.py wuffs-v0.4.c          # writes src/wuffs.c
    python3 tools/update_wuffs.py wuffs-v0.4.c --check  # compares src/wuffs.c with it

The release file comes from https://github.com/google/wuffs-mirror-release-c at the commit below,
folder release/c. The script drops whole modules and the C++ blocks, puts the license in front and
starts every name with k_: some stay visible to the linker, and a program may bring Wuffs too.

Wuffs 0.4.0-alpha.13 has a WebP decoder that is left out: it refuses valid files and gives other
pixels than libwebp for some (issues 210 and 211 of google/wuffs)."""

import hashlib
import pathlib
import re
import sys

COMMIT = "04a296e3ba98e00bcf0476f23a996e409eddc5c6"
SHA256 = "5b2475dcc2488cace29dc9e62d94b509c2176b8a5e0529387c8c4d369784ad6b"
MODULES = {"ADLER32", "BASE", "CRC32", "DEFLATE", "JPEG", "PNG", "ZLIB"}
MODULE = re.compile(r"#if !defined\(WUFFS_CONFIG__MODULES\) \|\|")
CPP = re.compile(r"#(ifdef __cplusplus|if defined\(__cplusplus\))\s*$")

NOTE = """/* PNG and JPEG decoders from Wuffs, a library by Google in a language whose compiler
   proves that no read or write leaves its buffer. tools/update_wuffs.py writes this file from
   the release of Wuffs. Do not edit it.

   Copyright 2023 The Wuffs Authors

   Permission is hereby granted, free of charge, to any
   person obtaining a copy of this software and associated
   documentation files (the "Software"), to deal in the
   Software without restriction, including without
   limitation the rights to use, copy, modify, merge,
   publish, distribute, sublicense, and/or sell copies of
   the Software, and to permit persons to whom the Software
   is furnished to do so, subject to the following
   conditions:

   The above copyright notice and this permission notice
   shall be included in all copies or substantial portions
   of the Software.

   THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
   ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
   TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
   PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
   SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
   CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
   OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
   IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
   DEALINGS IN THE SOFTWARE. */

"""


def unwanted(condition: str) -> bool:
    if MODULE.match(condition):
        names = re.findall(r"WUFFS_CONFIG__MODULE__(\w+)", condition)
        return not any(name.split("__")[0] in MODULES for name in names)
    return bool(CPP.match(condition))


def cut(text: str) -> str:
    lines = text.split("\n")
    kept: list[str] = []
    depth = 0
    at = 0
    while at < len(lines):
        end = at
        while lines[end].endswith("\\"):
            end += 1
        condition = " ".join(line.rstrip("\\") for line in lines[at : end + 1])
        if depth or unwanted(condition):
            if re.match(r"#\s*if", condition):
                depth += 1
            elif re.match(r"#\s*endif", condition):
                depth -= 1
            elif depth == 1 and re.match(r"#\s*(else|elif)", condition):
                sys.exit(f"line {at + 1}: a dropped block has an alternative")
        else:
            kept += lines[at : end + 1]
        at = end + 1
    return "\n".join(kept)


def main() -> None:
    release = pathlib.Path(sys.argv[1]).read_bytes()
    if hashlib.sha256(release).hexdigest() != SHA256:
        sys.exit(f"{sys.argv[1]} is not the release file of commit {COMMIT}")
    target = pathlib.Path(__file__).resolve().parent.parent / "src/wuffs.c"
    text = NOTE + re.sub(r"\b(sizeof__)?wuffs_", r"\1k_wuffs_", cut(release.decode()))
    if "--check" not in sys.argv:
        target.write_text(text)
    elif target.read_text() != text:
        sys.exit("src/wuffs.c differs from the release file")
    print(f"{target.name}: {len(text)} bytes")


if __name__ == "__main__":
    main()
