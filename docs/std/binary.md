# std.binary

Integers, IEEE-754 floats, LEB128 varints and UTF-8 text as bytes. The
multi-byte methods name their byte order.

```kestrel
import std.binary

let mut writer := binary.BinaryWriter()
writer.u16le(7)
writer.text("Kes")
let record := writer.toBytes()

let mut reader := binary.BinaryReader(record)
print(reader.u16le()?)    // 7
print(reader.text(3)?)    // Kes
```

A read returns its value and moves the position forward. A read that cannot be
completed returns an error and leaves the position alone.

## The BinaryReader

### `BinaryReader(data : Bytes)`

A reader over `data` at position 0.

| Argument | Meaning |
|---|---|
| `data : Bytes` | The buffer to read from. |

### `position() : Int`

The index of the next byte to read.

### `remaining() : Int`

The number of bytes after the position.

### `seek(position : Int) : void or Error`

Moves the position. Any index from `0` to the length is allowed, so
`seek(length)` is the end of the buffer. An index outside that range returns a
`RuntimeError.Contract`, and the position does not change.

| Argument | Meaning |
|---|---|
| `position : Int` | The new index. |

### Integer reads

| Method | Width | Meaning |
|---|---|---|
| `u8()`, `i8()` | 1 byte | Unsigned or signed byte. |
| `u16le()`, `u16be()` | 2 bytes | Unsigned 16-bit. |
| `i16le()`, `i16be()` | 2 bytes | Signed 16-bit, two's complement. |
| `u32le()`, `u32be()` | 4 bytes | Unsigned 32-bit. |
| `i32le()`, `i32be()` | 4 bytes | Signed 32-bit. |
| `u64le()`, `u64be()` | 8 bytes | Unsigned 64-bit. |
| `i64le()`, `i64be()` | 8 bytes | Signed 64-bit. |

Every read returns `Int or Error`. `Int` holds 64 bits, and `u64` keeps all of
them: a value at or above $2^{63}$ reads as a negative number. `i64` reads the
same bits as signed.

### Float reads

| Method | Width | Meaning |
|---|---|---|
| `f32le()`, `f32be()` | 4 bytes | IEEE-754 binary32, widened to `double`. |
| `f64le()`, `f64be()` | 8 bytes | IEEE-754 binary64, as `double`. |

Every read returns `double or Error`. Subnormals, infinities and NaN all
decode, and every value these methods write comes back unchanged.

### `varint() : Int or Error`

An unsigned LEB128 value: seven bits per byte, the low group first, and the top
bit of each byte saying that another byte follows. Every value up to
$2^{63} - 1$ fits in nine bytes. A tenth byte that carries more than bit 63
returns `RuntimeError.Parse`, and a buffer that ends in the middle returns
`RuntimeError.EndOfFile`.

```kestrel
let mut reader := binary.BinaryReader(Bytes([172, 2])?)
print(reader.varint()?)    // 300
```

### `zigzag() : Int or Error`

A signed LEB128 value: `0`, `-1`, `1`, `-2`, `2`, and so on. It reads a varint
and moves the sign into the low bit, so small negative numbers stay short.

```kestrel
let mut reader := binary.BinaryReader(Bytes([5])?)
print(reader.zigzag()?)    // -3
```

### `text(byteCount : Int) : String or Error`

The next `byteCount` bytes as UTF-8 text.

| Argument | Meaning |
|---|---|
| `byteCount : Int` | How many bytes to read. |

Bytes that are not valid UTF-8 return a `RuntimeError.Message`, and the position
does not change.

### `bytes(byteCount : Int) : Bytes or Error`

The next `byteCount` bytes, as a copy.

| Argument | Meaning |
|---|---|
| `byteCount : Int` | How many bytes to read. |

### `toEnd() : Bytes`

The rest of the buffer, and the position moves to its end.

## The BinaryWriter

### `BinaryWriter()`

A writer with an empty buffer.

### Integer writes

| Method | Width | Meaning |
|---|---|---|
| `u8(value)`, `i8(value)` | 1 byte | Byte. |
| `u16le(value)`, `u16be(value)` | 2 bytes | 16-bit. |
| `i16le(value)`, `i16be(value)` | 2 bytes | Signed 16-bit. |
| `u32le(value)`, `u32be(value)` | 4 bytes | 32-bit. |
| `i32le(value)`, `i32be(value)` | 4 bytes | Signed 32-bit. |
| `u64le(value)`, `u64be(value)` | 8 bytes | 64-bit. |
| `i64le(value)`, `i64be(value)` | 8 bytes | Signed 64-bit. |

Every write returns `void`. A write stops the program with a postcondition failure
when the value does not fit the width, or when a negative value reaches an
unsigned method. `u64` takes `0` to $2^{63} - 1$, the largest value an `Int`
holds.

```kestrel
let mut writer := binary.BinaryWriter()
writer.u8(255)
writer.i16be(-2)
print(writer.toBytes().toHex())    // fffffe
```

### Float writes

| Method | Width | Meaning |
|---|---|---|
| `f32le(value)`, `f32be(value)` | 4 bytes | IEEE-754 binary32. |
| `f64le(value)`, `f64be(value)` | 8 bytes | IEEE-754 binary64. |

`f32` rounds to the nearest binary32 value, with a tie going to the even one,
so a `double` with more precision than binary32 holds loses the extra bits. A
finite `double` larger than the largest binary32 value stops the program instead
of writing an infinity, and a value below the smallest subnormal rounds to zero.

`f64` writes every `double`, including NaN and both infinities. A NaN is
written as the quiet NaN `0x7ff8000000000000`. The payload bits do not survive
the conversion to a `double`, so a NaN that carries a payload reads back as one
without it.

### `varint(value : Int) : void`

Unsigned LEB128, the inverse of the read. A negative value stops the program.

### `zigzag(value : Int) : void`

Signed LEB128, the inverse of the read. The range is $-2^{62}$ to $2^{62} - 1$;
a value outside it stops the program.

### `text(value : String) : void`

The UTF-8 bytes of `value`.

### `bytes(value : Bytes) : void`

A copy of `value`.

### `length() : Int`

How many bytes have been written so far.

### `toBytes() : Bytes`

The bytes written so far, in order.

```kestrel
let mut writer := binary.BinaryWriter()
writer.varint(300)
print(writer.length())             // 2
print(writer.toBytes().toHex())    // ac02
```

## Many numbers at once

These functions convert a whole buffer in native code. The low byte comes first, as on
the processors that Kestrel supports. An encoder stops the program when `kind` cannot
hold a value.

### `decodeNumbers(bytes : Bytes, kind : String) : Array[double]`

The numbers in a buffer. `kind` is `float64`, `float32`, `float16`, `bfloat16`, `int64`,
`int32`, `int16`, `int8`, `uint64`, `uint32`, `uint16`, `uint8` or `bool`.

### `encodeNumbers(values : Array[double], kind : String) : Bytes`

The inverse.

### `decodeInts(bytes : Bytes, kind : String) : Array[Int]`

Whole numbers with every digit; a `double` is exact up to $2^{53}$. A `uint64` of $2^{63}$ or
more reads as a negative number.

### `encodeInts(values : Array[Int], kind : String) : Bytes`

The inverse of `decodeInts`.

```kestrel
let packed := binary.encodeInts([1, -2, 300].toArray(), "int16")
print(packed.toHex())                                // 0100feff2c01
print(binary.decodeInts(packed, "int16").toList())   // [1, -2, 300]
```

### `decompress(bytes : Bytes, format : String, size : Int) : Bytes or Error`

Unpacks compressed bytes. `format` is `deflate`, `gzip`, `snappy`, `lz4`
(one block without a frame) or `zstd`.

| Argument | Meaning |
|---|---|
| `bytes : Bytes` | The compressed bytes. |
| `format : String` | How they were packed. |
| `size : Int` | The size of the result, which formats such as zip and Parquet store beside the data. |

Damaged bytes, and a result of another size, are an error.

## Errors

| Case | When |
|---|---|
| `RuntimeError.EndOfFile` | A read needs more bytes than the buffer holds, or a varint ends in the middle. |
| `RuntimeError.Parse` | A varint carries more than 64 bits. |
| `RuntimeError.Message` | `text` reads bytes that are not valid UTF-8. |
| `RuntimeError.Contract` | `seek` receives an index outside `0..length`. |

A failed read leaves `position()` where it was, so the caller can catch the
error and try a different layout.

## Notes

- The byte order is in the method name: `u32le` writes the low byte first and
  `u32be` writes it last.
- A read of a fixed width consumes all of its bytes or none of them.
- `Bytes([...])` still checks each value, so the bytes a writer builds are
  always in `0..255`.
- The class names carry the `Binary` prefix because `Reader` and `Writer` are
  built-in resource types.
