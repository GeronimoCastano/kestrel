//! std.numpy: the array files of NumPy. `testdata/python/make.py` wrote the ones read here.
use kestrel::native::TemporaryDirectory;
use std::process::Command;

/// Runs a program beside the files that Python wrote, and gives its output or its error.
fn run(source: &str) -> Result<String, String> {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let files = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/python");
    for file in std::fs::read_dir(files).unwrap() {
        let path = file.unwrap().path();
        std::fs::copy(&path, directory.path().join(path.file_name().unwrap())).unwrap();
    }
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", "main.kes"])
        .current_dir(directory.path())
        .output()
        .unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    if output.status.success() {
        Ok(text(output.stdout))
    } else {
        Err(text(output.stderr))
    }
}

#[test]
fn every_type_of_a_npz_file_reads_plain_and_compressed() {
    for file in ["arrays.npz", "arrays_compressed.npz"] {
        let source = r#"import std.numpy
let all := numpy.loadAll("FILE")?
print(all.keys().length(), all.get("i8") == Some(numpy.load("FILE", "i8")?))
for (name in ["f8", "f4", "f2"]) {
    let a := numpy.load("FILE", name)?
    print(name, a.dType, a.shape, a.toDoubles()[21:])
}
for (name in ["i8", "i4", "u1", "b1", "big", "turned"]) {
    let a := numpy.load("FILE", name)?
    print(name, a.dType, a.shape, a.toInts()[:3])
}
print(numpy.load("FILE", "texts")?.toTexts(), numpy.load("FILE", "bytes")?.toTexts())
print(numpy.load("FILE", "b1")?.toBools()[:2], numpy.load("FILE", "one")?.toDoubles(), numpy.load("FILE", "none")?.shape)
print(match numpy.load("FILE", "z") { Error(e) => e.message().slice(0, 40), _ => "read" })
"#;
        assert_eq!(
            run(&source.replace("FILE", file)).unwrap(),
            "13 true
f8 float64 [2, 3, 4] [2.625, 2.75, 2.875]
f4 float32 [2, 3, 4] [2.625, 2.75, 2.875]
f2 float16 [2, 3, 4] [2.625, 2.75, 2.875]
i8 int64 [2] [4611686018427387905, -5]
i4 int32 [2, 3, 4] [-12, -11, -10]
u1 uint8 [2, 3, 4] [0, 1, 2]
b1 bool [2, 3, 4] [1, 0, 0]
big int32 [2, 3, 4] [0, 1, 2]
turned int64 [2, 3, 4] [0, 1, 2]
[héllo, a, , world] [ab, c]
[true, false] [3.5] [0, 3]
MESSAGE
"
            .replace(
                "MESSAGE",
                &format!("{file}: it has no array z. It has f8")
                    .chars()
                    .take(40)
                    .collect::<String>()
            ),
            "{file}"
        );
    }
}

#[test]
fn an_array_goes_to_a_tensor_and_to_kesnet_and_back() {
    let output = run(r#"import std.numpy
let a := numpy.load("turned.npy")?
print(a.toTensor().shape(), a.toInts() == (0..24).toList())
let x := Variable.fromArray([1.5, 2.0, 3.0, 4.0].toArray(), (2, 2)).to("float32")
numpy.save("x.npy", x)?
let y := numpy.load("x.npy")?
print(y.dType, y.shape, y.toVariable().dType(), y.toDoubles())
numpy.save("t.npy", Tensor([1.0, 2.0, 3.0], shape = (3, 1)))?
print(numpy.load("t.npy")?.toTensor().shape())
numpy.saveAll("many.npz", Map(
    "x" => y,
    "ids" => numpy.array([1, 9007199254740993]),
    "names" => numpy.array(["Bogotá", "", "x"]),
    "marks" => numpy.array([true, false]),
))?
let read := (name : String) => numpy.load("many.npz", name)
print(read("x")? == y, read("ids")?.toInts(), read("names")?.toTexts(), read("marks")?.toBools())
"#)
    .unwrap();
    assert_eq!(
        output,
        "[2, 3, 4] true
float32 [2, 2] float32 [1.5, 2.0, 3.0, 4.0]
[3, 1]
true [1, 9007199254740993] [Bogotá, , x] [true, false]
"
    );
}

/// The bytes that NumPy 2 writes for the same array.
#[test]
fn a_saved_file_has_the_header_of_numpy() {
    let output = run(r#"import std.numpy
import std.fs
numpy.save("a.npy", numpy.array([1, 2]))?
let bytes := fs.readBytes("a.npy")?
print(bytes.length(), bytes.slice(0, 10).toHex())
print(bytes.slice(10, 128).decodeUtf8()?.trim())
print(bytes.slice(127, 144).toHex())
"#)
    .unwrap();
    assert_eq!(
        output,
        "144 934e554d505901007600
{'descr': '<i8', 'fortran_order': False, 'shape': (2,), }
0a01000000000000000200000000000000
"
    );
}

#[test]
fn a_file_that_is_damaged_or_holds_objects_is_an_error() {
    let output = run(r#"import std.numpy
import std.fs
function why(path : String) : String with Effects = match numpy.load(path) { Error(e) => e.message(), _ => "read" }
print(why("objects.npy"))
print(why("arrays.npz"))
let whole := fs.readBytes("turned.npy")?
fs.writeBytes("short.npy", whole.slice(0, 200))?
print(why("short.npy"))
fs.writeBytes("cut.npz", fs.readBytes("arrays.npz")?.slice(0, 900))?
print(match numpy.loadAll("cut.npz") { Error(e) => e.message(), _ => "read" })
"#)
    .unwrap();
    assert_eq!(
        output,
        "objects.npy: it holds Python objects, and opening them would run code
arrays.npz: a .npz file has several arrays; pass a name too, or use loadAll
short.npy: the file ends too soon
cut.npz: this is no .npz file
"
    );
}
