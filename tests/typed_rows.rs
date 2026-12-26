//! `csv.decode`, `csv.encode` and `toml.decode`: files that become records and back.
use kestrel::{modules::check_source, native::TemporaryDirectory};
use std::process::Command;

fn stdout(source: &str) -> String {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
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

const ROW: &str = r#"import std.csv
import std.json
enum Kind {
    Food
    Travel
}
enum Shape {
    Dot
    Circle(double)
}
record Row(
    day : String,
    units : Int,
    price : double = 9.5,
    paid : Bool = false,
    kind : Kind = Kind.Food,
    note : Option[String] = None,
    count : Option[Int] = None,
    tags : List[String] = [],
    shape : Shape = Shape.Dot,
)
function show(text : String) : void with Effects {
    let rows : List[Row] or Error := csv.decode(text)
    print(match rows { Error(e) => e.message(), all => json.encode(all) })
}
"#;

#[test]
fn records_go_through_csv_and_come_back() {
    let output = stdout(&format!(
        "{ROW}{}",
        r#"let all := [
    Row("Mon, early", 3, 1.25, true, Kind.Travel, Some("say \"hi\"\nyou"), Some(4), ["a", "b,c"], Shape.Circle(2.5)),
    Row("", 9007199254740993),
    Row("true", -1, 0.1),
]
let text := csv.encode(all)
print(text)
let back : List[Row] := csv.decode(text)?
print(back == all)
let empty : List[Row] := []
print(csv.encode(empty))
let odd := [(1.0 / 0.0, Some(0.0 / 0.0)), (-1.0 / 0.0, None)]
let oddText := csv.encode(odd)
let oddBack : List[(double, Option[double])] := csv.decode(oddText)?
print(oddText, oddBack)
let pairs : List[(String, Option[Int])] := csv.decode("a;1\nb;\n", delimiter = ";")?
print(pairs, csv.encode(pairs, delimiter = ";") == "a;1\nb;\n")
record Price(unitPrice : double, most : Int = 2)
let prices : List[Price] := csv.decode("unit_price,shop\n2.5,x\n", snakeCase = true, ignoreUnknown = true)?
print(csv.encode(prices, snakeCase = true))
"#
    ));
    assert_eq!(
        output,
        "day,units,price,paid,kind,note,count,tags,shape\n\
         \"Mon, early\",3,1.25,true,Travel,\"say \"\"hi\"\"\nyou\",4,\"[\"\"a\"\",\"\"b,c\"\"]\",\"{\"\"Circle\"\":[2.5]}\"\n\
         ,9007199254740993,9.5,false,Food,,,[],Dot\n\
         true,-1,0.1,false,Food,,,[],Dot\n\n\
         true\n\
         day,units,price,paid,kind,note,count,tags,shape\n\n\
         inf,nan\n-inf,\n [(inf, Some(nan)), (-inf, None)]\n\
         [(a, Some(1)), (b, None)] true\n\
         unit_price,most\n2.5,2\n\n"
    );
}

// Columns in another order, a byte-order mark, Windows line ends, an empty line, spaces around a
// number, and an empty cell for a field with a default.
#[test]
fn a_file_from_a_spreadsheet_reads_as_it_is() {
    let output = stdout(&format!(
        "{ROW}{}",
        r#"show("\u{FEFF}units,day,price,paid\r\n 7 ,x,,TRUE\r\n\r\n8,,2,\r\n")
show("")
print(csv.parseRecords("\u{FEFF}name,n\nx,1\n\ny,2\n")?.map(r => r.get("name")).toList())
"#
    ));
    assert_eq!(
        output,
        "[{\"day\":\"x\",\"units\":7,\"price\":9.5,\"paid\":true,\"kind\":\"Food\",\"note\":null,\"count\":null,\"tags\":[],\"shape\":\"Dot\"},\
         {\"day\":\"\",\"units\":8,\"price\":2,\"paid\":false,\"kind\":\"Food\",\"note\":null,\"count\":null,\"tags\":[],\"shape\":\"Dot\"}]\n\
         []\n[Some(x), Some(y)]\n"
    );
}

#[test]
fn a_wrong_cell_is_an_error_that_names_the_row_and_the_column() {
    let output = stdout(&format!(
        "{ROW}{}",
        r#"for (text in [
    "day,units\nx,abc\n",
    "day,units,price\nx,1,2\ny,2,cheap\n",
    "day,units\nx,\n",
    "day,units,kind\nx,1,Fun\n",
    "day,units,paid\nx,1,yes\n",
    "day,units,tags\nx,1,3\n",
    "day\nx\n",
    "day,units,what\nx,1,2\n",
    "day,units,day\nx,1,2\n",
    "day,units\nx,1,2\n",
    "day,units\nx,\"1\n2\n",
]) {
    show(text)
}
let pairs : List[(Int, Kind)] or Error := csv.decode("1,Food\n2,Fun\n")
print(match pairs { Error(e) => e.message(), _ => "ok" })
let numbers : List[Int] or Error := csv.decode("1\n")
print(match numbers { Error(e) => e.message(), _ => "ok" })
"#
    ));
    assert_eq!(
        output,
        "CSV: row 2, column units: \"abc\" is not a whole number\n\
         CSV: row 3, column price: \"cheap\" is not a number\n\
         CSV: row 2, column units: the cell is empty\n\
         CSV: row 2, column kind: \"Fun\" is not a case of Kind.\n\
         CSV: row 2, column paid: \"yes\" is not true or false\n\
         CSV: row 2, column tags: expected List[String], found a number.\n\
         CSV: the column \"units\" is missing\n\
         CSV: no field has the name of the column \"what\"\n\
         CSV: the column \"day\" is there twice\n\
         CSV: row 2 has 3 fields, and 2 are expected\n\
         CSV: a quoted field that starts on line 2 is never closed\n\
         CSV: row 2, column 2: \"Fun\" is not a case of Kind.\n\
         CSV: a row becomes a record or a tuple, and this type is neither\n"
    );
}

#[test]
fn a_toml_file_becomes_a_record() {
    let output = stdout(
        r#"import std.json
import std.toml
enum Level {
    Debug
    Info
}
record Server(host : String, port : Int = 8080, tags : List[String] = [])
record Config(
    name : String,
    server : Server,
    level : Level = Level.Info,
    started : Option[String] = None,
    ratio : double = 0.5,
    mirrors : List[Server] = [],
)
for (text in [
    "name = \"kes\"\nlevel = \"Debug\"\nstarted = 2026-12-26T10:00:00Z\nratio = 2\n[server]\nhost = \"a\"\n[[mirrors]]\nhost = \"m\"\nport = 1\n",
    "name = \"kes\"\n[server]\nhost = \"a\"\nport = \"no\"\n",
    "name = \"kes\"\n[server]\nport = 1\n",
    "name = \"kes\"\nlevle = 1\n[server]\nhost = \"a\"\n",
    "name = \"kes\"\nratio = inf\n[server]\nhost = \"a\"\n",
    "name = \n",
]) {
    let config : Config or Error := toml.decode(text)
    print(match config { Error(e) => e.message(), _ => json.encode(config?) })
}
record Limits(maxSize : Int)
let limits : Limits := toml.decode("max_size = 9007199254740993\nx = 1\n", ignoreUnknown = true, snakeCase = true)?
print(limits)
"#,
    );
    assert_eq!(
        output,
        "{\"name\":\"kes\",\"server\":{\"host\":\"a\",\"port\":8080,\"tags\":[]},\"level\":\"Debug\",\"started\":\"2026-12-26T10:00:00Z\",\"ratio\":2,\"mirrors\":[{\"host\":\"m\",\"port\":1,\"tags\":[]}]}\n\
         TOML at server.port: \"no\" is not an in-range Int.\n\
         TOML at server: Server is missing field \"host\".\n\
         TOML: Config has no field \"levle\".\n\
         TOML: inf fits no field\n\
         TOML line 1: expected a value.\n\
         Limits(maxSize = 9007199254740993)\n"
    );
}

#[test]
fn a_call_without_a_type_asks_for_one() {
    let checked = check_source(
        "main.kes",
        "import std.csv\nlet rows := csv.decode(\"a\\n1\\n\")?\n",
    );
    let found = &checked.checked.diagnostics[0];
    assert_eq!(found.code, "E_TRAIT_BOUND");
    assert!(
        found.message.contains("nothing here says which one"),
        "{found:#?}"
    );
}
