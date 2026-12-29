//! std.kesdas.parquet: table files. `testdata/python/make.py` wrote the ones read here.
use kestrel::native::TemporaryDirectory;
use std::process::Command;

/// Runs a program beside the files that Python wrote, and gives its output.
fn run(source: &str) -> String {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let files = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/python");
    for file in std::fs::read_dir(files).unwrap() {
        let path = file.unwrap().path();
        std::fs::copy(&path, directory.path().join(path.file_name().unwrap())).unwrap();
    }
    let source = format!(
        "import std.kesdas\nimport std.kesdas.parquet.{{readParquet, writeParquet}}\n{source}"
    );
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", "main.kes"])
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Each compression, each encoding, both versions of a page, gaps, and two groups of rows.
#[test]
fn every_file_holds_the_same_table() {
    let output = run(r#"
let plain := readParquet("none.parquet")?
print(plain.shape(), plain.names)
print(plain.head(4).toCsv())
print(plain.tail(1).toCsv())
for (name in ["snappy", "gzip", "zstd", "lz4", "encodings", "int96"]) {
    print(name, readParquet(name + ".parquet")?.toCsv() == plain.toCsv())
}
"#);
    let lines: Vec<_> = output.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(
        lines,
        [
            "(40, 9) [id, small, price, short, ok, city, day, when, cost]",
            "id,small,price,short,ok,city,day,when,cost",
            "4611686018427387905,-20,0.0,0.0,True,Bogotá,1969-12-20,2020-02-28 23:59:59.500000,-0.2",
            "4611686018427387904,-19,0.25,0.25,False,Delft,1969-12-21,2020-02-29 00:00:00.500000,-0.19",
            "4611686018427387903,-18,0.5,0.5,False,,1969-12-22,2020-02-29 00:00:01.500000,-0.18",
            "4611686018427387902,-17,,0.75,,,1969-12-23,2020-02-29 00:00:02.500000,-0.17",
            "id,small,price,short,ok,city,day,when,cost",
            "4611686018427387866,19,9.75,9.75,True,Bogotá,1970-01-28,2020-02-29 00:00:38.500000,0.19",
            "snappy true",
            "gzip true",
            "zstd true",
            "lz4 true",
            "encodings true",
            "int96 true",
        ]
    );
}

#[test]
fn columns_pick_and_order_what_a_read_takes() {
    let output = run(r#"
let some := readParquet("zstd.parquet", columns = ["city", "id"])?
print(some.names, some.at("city").data.missing[:5])
print(readParquet("nested.parquet", columns = ["x"])?.shape())
print(match readParquet("nested.parquet") { Error(e) => e.message(), _ => "read" })
print(match readParquet("nested.parquet", columns = ["y"]) { Error(e) => e.message(), _ => "read" })
print(match readParquet("objects.npy") { Error(e) => e.message(), _ => "read" })
"#);
    assert_eq!(
        output,
        "[city, id] [false, false, false, true, false]
(2, 1)
The column tags has a record or a list in each row. Name the columns to read with `columns = [...]`
nested.parquet has no column y. It has x, tags
objects.npy is no Parquet file, or it is encrypted
"
    );
}

#[test]
fn a_written_table_reads_back_with_its_gaps_and_its_index() {
    let output = run(r#"
for (name in ["none", "index"]) {
    let frame := readParquet(name + ".parquet")?
    writeParquet(frame, "back.parquet")?
    let back := readParquet("back.parquet")?
    print(back.toCsv(includeIndex = true) == frame.toCsv(includeIndex = true), back.indexName, back.index.strs)
}
let long := DataFrame([Series((0..200000).toList(), name = "n")])
writeParquet(long, "long.parquet")?
print(readParquet("long.parquet")?.at("n").data.ints == (0..200000).toList())
let twice := DataFrame([Series([1], name = "a"), Series([2], name = "a")])
print(match writeParquet(twice, "twice.parquet") { Error(e) => e.message(), _ => "written" })
"#);
    assert_eq!(
        output,
        "true  []
true key [x, y, z]
true
A Parquet file needs a different name for each column
"
    );
}

/// A damaged file is an error and never a stop: each byte of a small one changes in turn.
#[test]
fn damage_is_an_error() {
    let output = run(r#"
import std.binary
import std.fs
let whole := fs.readBytes("index.parquet")?.toList()
let mut errors := 0
for (at in 0..whole.length()) {
    let copy := whole.toArray()
    copy[at] = 255 - copy[at]
    fs.writeBytes("bad.parquet", binary.encodeInts(copy, "uint8"))?
    match readParquet("bad.parquet") { Error(_) => { errors += 1 }, _ => {} }
}
print(errors > 100)
"#);
    assert_eq!(output, "true\n");
}
