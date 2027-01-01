//! Tests for `std.binary`: the wire bytes of every width in both orders, the
//! read/write round-trips, truncation, overflow and the varint boundaries.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

/// Runs a program through `kestrel run`, which loads the prelude and standard modules.
fn run(source: &str) -> Output {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("main.kes");
    std::fs::write(&file, source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .current_dir(dir.path())
        .output()
        .unwrap()
}

fn stdout(source: &str) -> String {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// A program that must stop, and the message it must stop with.
fn failure(source: &str) -> String {
    let output = run(source);
    assert!(
        !output.status.success(),
        "the program wrote a value that does not fit"
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn every_width_writes_the_known_bytes_in_both_orders() {
    let output = stdout(
        r####"import std.binary

let mut bytes := binary.BinaryWriter()
bytes.u8(0)
bytes.u8(127)
bytes.u8(128)
bytes.u8(255)
print(bytes.toBytes().toHex())

let mut signed := binary.BinaryWriter()
signed.i8(-128)
signed.i8(-1)
signed.i8(0)
signed.i8(127)
print(signed.toBytes().toHex())

let mut shorts := binary.BinaryWriter()
shorts.u16Le(4660)
shorts.u16Be(4660)
print(shorts.toBytes().toHex())

let mut signedShorts := binary.BinaryWriter()
signedShorts.i16Le(-2)
signedShorts.i16Be(-2)
print(signedShorts.toBytes().toHex())

let mut words := binary.BinaryWriter()
words.u32Le(305419896)
words.u32Be(305419896)
print(words.toBytes().toHex())

let mut signedWords := binary.BinaryWriter()
signedWords.i32Le(-2)
signedWords.i32Be(-2)
print(signedWords.toBytes().toHex())

let mut longs := binary.BinaryWriter()
longs.u64Le(81985529216486895)
longs.u64Be(81985529216486895)
print(longs.toBytes().toHex())

let mut signedLongs := binary.BinaryWriter()
signedLongs.i64Le(-2)
signedLongs.i64Be(-2)
print(signedLongs.toBytes().toHex())

let mut floats := binary.BinaryWriter()
floats.f32Le(1.5)
floats.f32Be(1.5)
floats.f64Le(1.5)
floats.f64Be(1.5)
floats.f32Le(-2.5)
floats.f64Le(0.1)
floats.f64Le(4.9406564584124654e-324)
floats.f32Le(9.9999999999999998e-46)
print(floats.toBytes().toHex())
"####,
    );
    assert_eq!(
        output,
        "007f80ff
80ff007f
34121234
fefffffe
7856341212345678
fefffffffffffffe
efcdab89674523010123456789abcdef
fefffffffffffffffffffffffffffffe
0000c03f3fc00000000000000000f83f3ff8000000000000000020c09a9999999999b93f010000000000000001000000
"
    );
}

#[test]
fn every_read_round_trips_with_its_write() {
    let output = stdout(
        r####"import std.binary

let mut writer := binary.BinaryWriter()
writer.u8(200)
writer.i8(-5)
writer.u16Le(40000)
writer.u16Be(40001)
writer.u32Le(3000000000)
writer.u32Be(3000000001)
writer.u64Le(1234567890123456789)
writer.u64Be(1234567890123456790)
writer.i16Le(-12345)
writer.i16Be(-12346)
writer.i32Le(-2000000000)
writer.i32Be(-2000000001)
writer.i64Le(-4000000000000000000)
writer.i64Be(-4000000000000000001)
writer.f32Le(1.5)
writer.f32Be(-2.5)
writer.f64Le(0.5)
writer.f64Be(-0.5)
writer.varint(16384)
writer.zigzag(-300)
writer.text("Kestrel ✓")
writer.bytes(Bytes([1, 2, 3])?)
let record := writer.toBytes()
print(record.length())

let mut reader := binary.BinaryReader(record)
print(reader.u8()?)
print(reader.i8()?)
print(reader.u16Le()?)
print(reader.u16Be()?)
print(reader.u32Le()?)
print(reader.u32Be()?)
print(reader.u64Le()?)
print(reader.u64Be()?)
print(reader.i16Le()?)
print(reader.i16Be()?)
print(reader.i32Le()?)
print(reader.i32Be()?)
print(reader.i64Le()?)
print(reader.i64Be()?)
print(reader.f32Le()?)
print(reader.f32Be()?)
print(reader.f64Le()?)
print(reader.f64Be()?)
print(reader.varint()?)
print(reader.zigzag()?)
print(reader.text(11)?)
print(reader.bytes(3)?.toHex())
print(reader.remaining())
"####,
    );
    assert_eq!(
        output,
        "101
200
-5
40000
40001
3000000000
3000000001
1234567890123456789
1234567890123456790
-12345
-12346
-2000000000
-2000000001
-4000000000000000000
-4000000000000000001
1.5
-2.5
0.5
-0.5
16384
-300
Kestrel ✓
010203
0
"
    );
}

#[test]
fn varints_cover_every_boundary() {
    let output = stdout(
        r####"import std.binary

for (n in [0, 127, 128, 16383, 16384, 4611686018427387903]) {
    let mut writer := binary.BinaryWriter()
    writer.varint(n)
    let hex := writer.toBytes().toHex()
    let mut reader := binary.BinaryReader(writer.toBytes())
    let back := reader.varint()?
    print(f"{n} {hex} {back}")
}
for (n in [0, -1, 1, -2, 2, -4611686018427387904, 4611686018427387903]) {
    let mut writer := binary.BinaryWriter()
    writer.zigzag(n)
    let hex := writer.toBytes().toHex()
    let mut reader := binary.BinaryReader(writer.toBytes())
    let back := reader.zigzag()?
    print(f"{n} {hex} {back}")
}
"####,
    );
    assert_eq!(
        output,
        "0 00 0
127 7f 127
128 8001 128
16383 ff7f 16383
16384 808001 16384
4611686018427387903 ffffffffffffffff3f 4611686018427387903
0 00 0
-1 01 -1
1 02 1
-2 03 -2
2 04 2
-4611686018427387904 ffffffffffffffff7f -4611686018427387904
4611686018427387903 feffffffffffffff7f 4611686018427387903
"
    );
}

#[test]
fn seek_and_remaining_track_the_position() {
    let output = stdout(
        r####"import std.binary

let mut reader := binary.BinaryReader(Bytes([10, 20, 30, 40])?)
print(reader.remaining())
let first := reader.u8()?
print(first)
reader.seek(3)?
let last := reader.u8()?
print(last)
reader.seek(0)?
let pair := reader.u16Le()?
print(pair)
print(reader.position())
print(reader.remaining())
reader.seek(4)?
print(reader.toEnd().length())
print(reader.position())
let nothing := reader.bytes(0)?
print(nothing.length())
"####,
    );
    assert_eq!(output, "4\n10\n40\n5130\n2\n2\n0\n4\n0\n");

    let found = failure(
        r####"import std.binary
let mut reader := binary.BinaryReader(Bytes([1, 2])?)
reader.seek(3)?
"####,
    );
    assert!(found.contains("seek(3) is outside 0..2"), "{found}");

    let output = stdout(
        r####"import std.binary

let mut reader := binary.BinaryReader(Bytes([1, 2, 3])?)
let first := reader.u8()?
print(first)
print(reader.remaining())
match reader.u32Le() {
    value => print(value),
    _ => print("short"),
}
print(reader.position())
"####,
    );
    assert_eq!(output, "1\n2\nshort\n1\n");
}

#[test]
fn a_reading_past_the_end_names_the_short_case() {
    let found = failure(
        r####"import std.binary
let mut reader := binary.BinaryReader(Bytes([1])?)
let value := reader.u32Le()?
"####,
    );
    assert!(
        found.contains("a read of 4 byte(s) at position 0 has only 1"),
        "{found}"
    );

    let found = failure(
        r####"import std.binary
let mut reader := binary.BinaryReader(Bytes([128])?)
let value := reader.varint()?
"####,
    );
    assert!(
        found.contains("a varint at position 0 ends after 1 byte(s)"),
        "{found}"
    );

    let found = failure(
        r####"import std.binary
let mut reader := binary.BinaryReader(Bytes([255, 255, 255, 255, 255, 255, 255, 255, 255, 255])?)
let value := reader.varint()?
"####,
    );
    assert!(found.contains("does not fit in an Int"), "{found}");

    let found = failure(
        r####"import std.binary
let mut reader := binary.BinaryReader(Bytes([255])?)
let value := reader.text(1)?
"####,
    );
    assert!(found.contains("are not valid UTF-8"), "{found}");
}

/// A program tells the kinds of failure apart by their case.
#[test]
fn a_failure_has_a_case_that_a_program_can_match() {
    let output = stdout(
        r####"import std.binary
function kind(e : Error) : String = match e {
    RuntimeError.EndOfFile(_) => "end of file",
    RuntimeError.Contract(_) => "contract",
    RuntimeError.Parse(_) => "parse",
    RuntimeError.Message(_) => "message",
    _ => "another",
}
let mut reader := binary.BinaryReader(Bytes([128])?)
match reader.u32Le() { Error(e) => print(kind(e)), _ => print("read") }
match reader.varint() { Error(e) => print(kind(e)), _ => print("read") }
match reader.seek(3) { Error(e) => print(kind(e)), _ => print("moved") }
let mut long := binary.BinaryReader(Bytes([255, 255, 255, 255, 255, 255, 255, 255, 255, 255])?)
match long.varint() { Error(e) => print(kind(e)), _ => print("read") }
let mut words := binary.BinaryReader(Bytes([255])?)
match words.text(1) { Error(e) => print(kind(e)), _ => print("read") }
"####,
    );
    assert_eq!(
        output,
        "end of file\nend of file\ncontract\nparse\nmessage\n"
    );
}

#[test]
fn a_write_that_does_not_fit_stops_the_program() {
    for (source, wanted) in [
        (
            "import std.binary\nlet mut writer := binary.BinaryWriter()\nlet n := 300\nwriter.u8(n)\n",
            "value >= 0 && value < 256",
        ),
        (
            "import std.binary\nlet mut writer := binary.BinaryWriter()\nlet n := -1\nwriter.u16Be(n)\n",
            "value >= 0 && value < 65536",
        ),
        (
            "import std.binary\nlet mut writer := binary.BinaryWriter()\nlet n := 128\nwriter.i8(n)\n",
            "value >= -128 && value <= 127",
        ),
        (
            "import std.binary\nlet mut writer := binary.BinaryWriter()\nlet n := -1\nwriter.varint(n)\n",
            "value >= 0",
        ),
    ] {
        let found = failure(source);
        assert!(found.contains("Postcondition failed"), "{source}\n{found}");
        assert!(found.contains(wanted), "{source}\n{found}");
    }

    let found = failure(
        "import std.binary\nlet mut writer := binary.BinaryWriter()\nlet x : double = 1.0e300\nwriter.f32Le(x)\n",
    );
    assert!(found.contains("Postcondition failed"), "{found}");
    assert!(found.contains("3.4028234663852886e38"), "{found}");
}

#[test]
fn floats_round_trip_their_special_values() {
    let output = stdout(
        r####"import std.binary

let mut writer := binary.BinaryWriter()
writer.f64Le(1.0 / 0.0)
writer.f64Le(-1.0 / 0.0)
writer.f64Le(0.0 / 0.0)
writer.f32Be(1.0 / 0.0)
writer.f32Be(-1.0 / 0.0)
writer.f32Be(0.0 / 0.0)
print(writer.toBytes().toHex())

let mut reader := binary.BinaryReader(writer.toBytes())
let positive := reader.f64Le()?
print(positive)
let negative := reader.f64Le()?
print(negative)
let notANumber := reader.f64Le()?
print(notANumber.isNaN())
print(reader.f32Be()?)
print(reader.f32Be()?)
let floatNaN := reader.f32Be()?
print(floatNaN.isNaN())

// A payload does not survive the trip through a double, so writing a NaN
// produces the canonical quiet NaN.
let mut payload := binary.BinaryReader(Bytes([1, 0, 0, 0, 0, 0, 248, 127])?)
let value := payload.f64Le()?
print(value.isNaN())
let mut again := binary.BinaryWriter()
again.f64Le(value)
print(again.toBytes().toHex())

// The 64-bit pattern is read as two's complement, so the top bit makes it negative.
let mut full := binary.BinaryReader(Bytes([255, 255, 255, 255, 255, 255, 255, 255])?)
print(full.u64Le()?)
"####,
    );
    assert_eq!(
        output,
        "000000000000f07f000000000000f0ff000000000000f87f7f800000ff8000007fc00000
inf
-inf
true
inf
-inf
true
true
000000000000f87f
-1
"
    );
}

#[test]
fn whole_numbers_keep_every_digit() {
    let output = stdout(
        r#"import std.binary
let bytes := binary.encodeInts([1, -2, 9007199254740993].toArray(), "int64")
print(bytes.length(), binary.decodeInts(bytes, "int64").toList())
print(binary.decodeInts(binary.encodeInts([0, 255].toArray(), "uint8"), "uint8").toList())
"#,
    );
    assert_eq!(output, "24 [1, -2, 9007199254740993]\n[0, 255]\n");
    assert!(
        failure(
            "import std.binary\nprint(binary.encodeInts([256].toArray(), \"uint8\").length())\n"
        )
        .contains("runtime error")
    );
}

/// Python's zlib and gzip, and PyArrow's Snappy, LZ4 and Zstandard, wrote these bytes.
#[test]
fn compressed_bytes_open_in_every_format() {
    let output = stdout(
        r#"import std.binary
import std.encoding
let packed := [PACKED]
for ((format, hex) in packed) {
    print(format, binary.decompress(encoding.hexDecodeBytes(hex)?, format, 60)?.decodeUtf8()?)
}
print(match binary.decompress("abc".bytes(), "zstd", 5) { Error(e) => e.message(), _ => "read" })
print(match binary.decompress("abc".bytes(), "zip", 5) { Error(e) => e.message(), _ => "read" })
"#
        .replace("PACKED", PACKED)
        .as_str(),
    );
    let text = "kestrel kestrel kestrel falcon falcon kestrel kestrel hawk!!";
    let mut expected: String = ["deflate", "gzip", "snappy", "lz4", "zstd"]
        .iter()
        .map(|format| format!("{format} {text}\n"))
        .collect();
    expected += "The compressed data is damaged\nstd.binary: no format zip\n";
    assert_eq!(output, expected);
}

const PACKED: &str = r#"("deflate", "cb4e2d2e294acd51c846a3d3127392f3f36014ba6c466279b6a22200"),
("gzip", "1f8b0800000000000213cb4e2d2e294acd51c846a3d3127392f3f36014ba6c466279b6a2220015501fef3c000000"),
("snappy", "3c1c6b65737472656c203e08001466616c636f6e11073e1e00146861776b2121"),
("lz4", "8c6b65737472656c2008006466616c636f6e07000c1e00606861776b2121"),
("zstd", "28b52ffd203cfd0000a06b65737472656c2066616c636f6e6861776b212103004121a0429421850b")"#;
