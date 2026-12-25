# std.encoding

Base64, hex and percent escapes, CRC-32, SHA-256 and HMAC-SHA256 over the
UTF-8 bytes of a `String`, plus version 4 and version 7 UUIDs.

```kestrel
import std.encoding

print(encoding.base64Encode("hello"))    // aGVsbG8=
print(encoding.hexEncode("hello"))       // 68656c6c6f
print(encoding.percentEncode("a b&c"))   // a%20b%26c
print(encoding.crc32("hello"))           // 907060870
print(encoding.sha256("hello"))
```

```text
2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824
```

## Functions

### `base64Encode(data : Bytes or String, urlSafe : Bool = false) : String`

Standard Base64 with `+` and `/`, padded with `=`. With `urlSafe = true`, it uses
`-` and `_` and leaves out the padding, for URLs and file names.

| Argument | Meaning |
|---|---|
| `data` | The bytes to encode, or text, which stands for its UTF-8 bytes. |
| `urlSafe : Bool` | Whether to write the URL form. |

```kestrel
print(encoding.base64Encode("Kestrel"))                       // S2VzdHJlbA==
print(encoding.base64Encode(fs.readBytes("photo.png")?))
print(encoding.base64Encode(Bytes([255, 254])?, urlSafe = true))    // __4
```

### `base64DecodeBytes(text : String, urlSafe : Bool = false) : Bytes or Error`

The bytes that Base64 text stands for. Input that is not valid Base64 is an error.
With `urlSafe = true`, it reads the URL form, where the padding is optional.

| Argument | Meaning |
|---|---|
| `text : String` | The Base64 text. |
| `urlSafe : Bool` | Whether the text is in the URL form. |

### `base64Decode(text : String, urlSafe : Bool = false) : String or Error`

Like `base64DecodeBytes`, for Base64 that holds text. Bytes that are not UTF-8 are
an error.

| Argument | Meaning |
|---|---|
| `text : String` | The Base64 text. |
| `urlSafe : Bool` | Whether the text is in the URL form. |

### `hexEncode(text : String) : String`

Lower-case hexadecimal, two digits per byte. For Bytes, use `data.toHex()`.

| Argument | Meaning |
|---|---|
| `text : String` | The text to encode. |

### `hexDecodeBytes(text : String) : Bytes or Error`

The bytes that hexadecimal text stands for. An odd number of digits or a non-hex
character is an error.

| Argument | Meaning |
|---|---|
| `text : String` | The hexadecimal text. |

### `hexDecode(text : String) : String or Error`

Like `hexDecodeBytes`, for digits that hold text. Bytes that are not UTF-8 are an
error.

| Argument | Meaning |
|---|---|
| `text : String` | The hexadecimal text. |

### `percentEncode(text : String) : String`

RFC 3986 percent encoding. The unreserved characters `A-Z`, `a-z`, `0-9`, `-`,
`.`, `_` and `~` stay as they are; every other byte becomes `%XX` with uppercase
hex digits. A space becomes `%20`, not `+`, and `+` itself becomes `%2B`.

| Argument | Meaning |
|---|---|
| `text : String` | The text to encode, as UTF-8 bytes. |

```kestrel
print(encoding.percentEncode("a b&c"))   // a%20b%26c
print(encoding.percentEncode("café"))    // caf%C3%A9
```

### `percentDecode(text : String) : String or Error`

Decodes RFC 3986 percent escapes. A `%` that is not followed by two hexadecimal
digits is an error that names the byte where the escape starts, and decoded
bytes that are not valid UTF-8 are also an error. A `+` is not a space: it stays
a `+`.

| Argument | Meaning |
|---|---|
| `text : String` | The text with percent escapes. |

```kestrel
print(encoding.percentDecode("a%20b%26c")?)   // a b&c
print(encoding.percentDecode("a+b")?)         // a+b
```

### `crc32(data : Bytes or String) : Int`

The CRC-32 checksum, as an unsigned 32-bit value in an `Int`.

| Argument | Meaning |
|---|---|
| `data` | The bytes to check, or text, which stands for its UTF-8 bytes. |

### `sha256(data : Bytes or String) : String`

The SHA-256 digest, as 64 lower-case hexadecimal characters.

| Argument | Meaning |
|---|---|
| `data` | The bytes to hash, or text, which stands for its UTF-8 bytes. |

### `hmacSha256(key : String, message : String) : String`

HMAC-SHA256 as RFC 2104 defines it, as 64 lower-case hexadecimal characters.
The key is hashed first when it is longer than the 64-byte block. The key and the
message can also both be Bytes.

| Argument | Meaning |
|---|---|
| `key : String` | The secret key or password. |
| `message : String` | The message to authenticate. |

```kestrel
print(encoding.hmacSha256("key", "The quick brown fox jumps over the lazy dog"))
```

```text
f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8
```

### `sameSecret(a : Bytes, b : Bytes) : Bool`

Whether two secrets are equal. The time it takes does not depend on where they
differ. `==` stops at the first difference, so an attacker who measures many
answers can find a secret one byte at a time. Use `sameSecret` for tokens and
signatures. Two Strings work too.

| Argument | Meaning |
|---|---|
| `a, b : Bytes` | The two secrets. Their lengths are not hidden. |

```kestrel
let expected := encoding.hmacSha256("key", "message")
print(encoding.sameSecret(expected, "a guess"))   // false
```

### `uuidV4() : String`

A random version 4 UUID from the system's secure random source, so nobody can
guess it. It needs `with Effects`.

```kestrel
let id := encoding.uuidV4()
```

### `uuidV4(mut rng : Rng) : String`

A random version 4 UUID in lower-case `8-4-4-4-12` form, with the version nibble
`4` and the RFC 4122 variant bits `10xx`. The generator advances, so it is
passed as `mut`.

| Argument | Meaning |
|---|---|
| `rng : Rng` | The random generator to advance. |

```kestrel
import std.random.{Rng}

let mut rng := Rng.seeded(7)
print(encoding.uuidV4(rng))   // dc281ba4-2a12-4be7-a5ef-e5b8dcfe069d
```

### `uuidV7(unixMillis : Int) : String`

A version 7 UUID whose random part comes from the system's secure random source.
It needs `with Effects`.

### `uuidV7(unixMillis : Int, mut rng : Rng) : String`

A version 7 UUID. The first 48 bits are the Unix millisecond timestamp in
big-endian order; the version nibble is `7` and the rest is random. Two values
made with increasing timestamps sort in text order, but two values in the same
millisecond are random and do not.

| Argument | Meaning |
|---|---|
| `unixMillis : Int` | Unix time in milliseconds, from 0 to 2^48 - 1. |
| `rng : Rng` | The random generator to advance. |

```kestrel
let mut rng := Rng.seeded(7)
print(encoding.uuidV7(1700000000000, rng))   // 018bcfe5-6800-7be7-a5ef-e5b8dcfe069d
print(encoding.uuidV7(1700000000001, rng))   // 018bcfe5-6801-77e8-89fb-84e88e33752a
```

## Notes

- Every function works on the UTF-8 bytes of the string, so a multi-byte
  character contributes several bytes.
- `hexDecode(hexEncode(x))`, `base64Decode(base64Encode(x))` and
  `percentDecode(percentEncode(x))` return `x`.
- `percentDecode` does not treat `+` as a space. A form body that uses `+` for
  spaces needs the `+` characters replaced with `%20` before decoding.
- SHA-256 and HMAC-SHA256 come from [HACL*](https://github.com/hacl-star/hacl-star),
  which Python's `hashlib` uses too. Its authors proved that the code computes what
  the standard says and that its time does not depend on the secrets. It is part of
  your program, so there is no OpenSSL dependency.
- `uuidV7` values sort in text order because the timestamp is the prefix. The
  random rest is not ordered.
- With an `Rng`, the UUIDs repeat for the same seed, which suits tests. Do not use
  them as secrets. Without one, they come from the system's secure source.
