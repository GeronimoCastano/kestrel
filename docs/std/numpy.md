# std.numpy

Arrays in the files of NumPy: `.npy` for one array and `.npz` for several with names.
The module reads and writes them without Python.

```kestrel
import std.numpy

numpy.save("grades.npy", Tensor([7.5, 9.0, 6.0, 8.25], shape = (2, 2)))?

let grades := numpy.load("grades.npy")?
print(grades.dtype, grades.shape)    // float64 [2, 2]
print(grades.toTensor()[0, 1])       // 9.0
```

In Python, `np.load("grades.npy")` reads that file.

## Reading

### `load(path : String) : NumpyArray or Error`

The array of a `.npy` file.

| Argument | Meaning |
|---|---|
| `path : String` | The file to read. |

### `load(path : String, name : String) : NumpyArray or Error`

One array of a `.npz` file, which `np.savez` and `np.savez_compressed` write.

| Argument | Meaning |
|---|---|
| `path : String` | The `.npz` file. |
| `name : String` | The name that Python gave the array, as in `np.savez("run.npz", weights=w)`. |

```kestrel
let weights := numpy.load("run.npz", "weights")?
```

### `loadAll(path : String) : Map[String, NumpyArray] or Error`

Every array of a `.npz` file by name.

```kestrel
for ((name, values) in numpy.loadAll("run.npz")?) { print(f"{name}: {values.shape}") }
```

## The NumpyArray

`record NumpyArray(shape : List[Int], dtype : String, data : Bytes)` holds the numbers
as the file had them, row by row. Choose what to turn them into:

| Method | Gives |
|---|---|
| `count() : Int` | How many values there are. |
| `toTensor() : DynTensor[double]` | A tensor for `std.numeric`, with every number as a double. |
| `toVariable() : Variable` | A value for `std.kesnet`, which keeps the type: `float32` stays 32 bits. |
| `toDoubles() : List[double]` | The numbers in one list. |
| `toInts() : List[Int]` | Whole numbers, exact up to 64 bits. |
| `toBools() : List[Bool]` | True for each value other than zero. |
| `toTexts() : List[String]` | The texts of an array of `str` or `bytes`. |

`dtype` is a name such as `"float32"`, `"int64"`, `"uint8"`, `"bool"` or `"str"`.

## Writing

### `save(path : String, value) : void or Error`

Writes one array as `.npy`. The value is a `DynTensor[double]`, a `Variable` or a
`NumpyArray`. A Variable keeps its type.

### `saveAll(path : String, values : Map[String, NumpyArray]) : void or Error`

Writes several arrays as `.npz`, without compression, up to 4 GB.

```kestrel
numpy.saveAll(
    "run.npz",
    Map("losses" => numpy.array([0.9, 0.4, 0.2]), "labels" => numpy.array(["cat", "dog"])),
)?
```

### `array(values) : NumpyArray`

Makes an array of a `DynTensor[double]`, a `Variable`, or a List of Int, double, Bool or
String. The numbers become `int64` and `float64`.

## Limits

- Arrays of Python objects are Python programs, and the module refuses them. So do
  complex numbers, dates and records with named fields. The error names the type.
- `load` checks the size and the checksum before it uses a file, so a damaged file is an
  error.
- An array takes its whole size in memory. There is no `mmap_mode`.
