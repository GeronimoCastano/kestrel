"""Writes the files in this folder, which tests/numpy.rs and tests/parquet.rs read.

Run it with NumPy, pandas and PyArrow installed: python3 make.py
"""

import datetime
import decimal
import os

import numpy
import pandas
import pyarrow
import pyarrow.parquet

os.chdir(os.path.dirname(os.path.abspath(__file__)))

grid = numpy.arange(24).reshape(2, 3, 4)
arrays = {
    "f8": grid / 8,
    "f4": (grid / 8).astype("f4"),
    "f2": (grid / 8).astype("f2"),
    "i8": numpy.array([2**62 + 1, -5]),
    "i4": (grid - 12).astype("i4"),
    "u1": grid.astype("u1"),
    "b1": grid % 3 == 0,
    "big": grid.astype(">i4"),
    "turned": numpy.asfortranarray(grid),
    "texts": numpy.array([["héllo", "a"], ["", "world"]]),
    "bytes": numpy.array([b"ab", b"c"]),
    "one": numpy.array(3.5),
    "none": numpy.zeros((0, 3)),
}
numpy.savez("arrays.npz", **arrays)
numpy.savez_compressed("arrays_compressed.npz", **arrays)
numpy.save("turned.npy", arrays["turned"])
numpy.save("objects.npy", numpy.array([{}, 1], dtype=object), allow_pickle=True)

rows = 40
start = datetime.datetime(2020, 2, 28, 23, 59, 59, 500000)


def gaps(values):
    return [None if at % 7 == 3 else value for at, value in enumerate(values)]


table = pyarrow.table({
    "id": pyarrow.array([2**62 + 1 - at for at in range(rows)]),
    "small": pyarrow.array([at - 20 for at in range(rows)], pyarrow.int8()),
    "price": pyarrow.array(gaps([at / 4 for at in range(rows)])),
    "short": pyarrow.array([at / 4 for at in range(rows)], pyarrow.float32()),
    "ok": pyarrow.array(gaps([at % 3 == 0 for at in range(rows)])),
    "city": pyarrow.array(gaps([["Bogotá", "Delft", ""][at % 3] for at in range(rows)])),
    "day": pyarrow.array([datetime.date(1969, 12, 20) + datetime.timedelta(days=at) for at in range(rows)]),
    "when": pyarrow.array([start + datetime.timedelta(seconds=at) for at in range(rows)], pyarrow.timestamp("us")),
    "cost": pyarrow.array([decimal.Decimal(at - 20) / 100 for at in range(rows)], pyarrow.decimal128(12, 2)),
})
for codec in ["none", "snappy", "gzip", "zstd", "lz4"]:
    pyarrow.parquet.write_table(table, f"{codec}.parquet", compression=codec, row_group_size=25)
pyarrow.parquet.write_table(
    table,
    "encodings.parquet",
    compression="zstd",
    data_page_version="2.0",
    use_dictionary=False,
    column_encoding={
        "id": "DELTA_BINARY_PACKED",
        "small": "DELTA_BINARY_PACKED",
        "price": "BYTE_STREAM_SPLIT",
        "ok": "RLE",
        "city": "DELTA_BYTE_ARRAY",
        "when": "DELTA_BINARY_PACKED",
    },
)
pyarrow.parquet.write_table(table, "int96.parquet", use_deprecated_int96_timestamps=True)
pandas.DataFrame({"a": [1, 2, 3]}, index=pandas.Index(["x", "y", "z"], name="key")).to_parquet("index.parquet")
pyarrow.parquet.write_table(pyarrow.table({"x": [1, 2], "tags": [["a"], ["b", "c"]]}), "nested.parquet")
