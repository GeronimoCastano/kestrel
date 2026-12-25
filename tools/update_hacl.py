#!/usr/bin/env python3
"""Writes src/hacl_sha256.c from the copy of HACL* that CPython keeps.

    python3 tools/update_hacl.py path/to/cpython

HACL* is proved correct, so the parts are copied and never edited. Name the version of
CPython and the revision in Modules/_hacl/refresh.sh below when you update.
"""

import pathlib
import sys

NOTE = """

/* SHA-256 and HMAC-SHA256 from HACL*. Its authors proved that the code computes what the
   standard says, stays inside its memory and takes a time that does not depend on the
   secrets. Python's hashlib uses the same code. These parts are unchanged from
   Modules/_hacl of CPython 3.14.0, which copies https://github.com/hacl-star/hacl-star at
   4ef25b547b377dcef855db4289c6a00580e7221c.

   tools/update_hacl.py writes this file. Do not edit it. */

"""


def part(text, start, end):
    begin = text.index(start)
    return text[begin : text.index(end, begin)]


def main():
    folder = pathlib.Path(sys.argv[1]) / "Modules" / "_hacl"
    sha = (folder / "Hacl_Hash_SHA2.c").read_text()
    tables = (folder / "internal" / "Hacl_Hash_SHA2.h").read_text()
    mac = (folder / "Hacl_HMAC.c").read_text()
    constant = "static const\nuint{}_t\nHacl_Hash_SHA2_{}"
    name = mac.index("Hacl_HMAC_compute_sha2_256(")
    begin = mac.rindex("/**", 0, name)
    pieces = [
        sha[: sha.index("*/") + 2],
        NOTE,
        part(tables, constant.format(32, "h256"), constant.format(64, "h384")),
        part(tables, constant.format(32, "k224_256"), constant.format(64, "k384_512")),
        part(sha, "void Hacl_Hash_SHA2_sha256_init", "void Hacl_Hash_SHA2_sha224_init"),
        part(
            sha,
            "/**\nHash `input`, of len `input_len`, into `output`, an array of 32 bytes.",
            "Hacl_Streaming_MD_state_32 *Hacl_Hash_SHA2_malloc_224",
        ),
        mac[begin : mac.index("\n}\n", name) + 3],
    ]
    target = pathlib.Path(__file__).resolve().parent.parent / "src" / "hacl_sha256.c"
    target.write_text("".join(pieces))


main()
