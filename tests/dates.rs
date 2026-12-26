//! `std.datetime` in other orders than ISO 8601, and a `DateTime` in JSON, CSV, TOML and SQL.
use kestrel::native::TemporaryDirectory;
use std::process::Command;

fn run(source: &str) -> String {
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

const SHOW: &str = r#"import std.datetime
function iso(text : String) : String =
    match datetime.parse(text) { Error(e) => e.message(), t => datetime.format(t) }
function read(text : String, pattern : String) : String =
    match datetime.parse(text, pattern) { Error(e) => e.message(), t => datetime.format(t) }
"#;

#[test]
fn iso_text_may_leave_out_seconds_and_carry_a_fraction() {
    let program = r#"
print(iso("2026-12-06"))
print(iso("2026-12-06 03:05"))
print(iso("2026-12-06T03:05:09.123+01:00"))
print(iso("2026-12-06 03:05:01+01"))
print(iso("2026-12-06T03:05:01-0230"))
print(iso("2026-12-06T25:00:00Z"))
print(iso("2026-02-30"))
print(iso("2026-12-06T03:05:01.Z"))
print(iso("2026-12-06T03:05:01+1"))
print(iso("2026-12-06T03:05:01+020:0"))
print(iso("soon"))
"#;
    assert_eq!(
        run(&format!("{SHOW}{program}")),
        r#"2026-12-06T00:00:00Z
2026-12-06T03:05:00Z
2026-12-06T02:05:09Z
2026-12-06T02:05:01Z
2026-12-06T05:35:01Z
"2026-12-06T25:00:00Z" has no valid HH:MM:SS time.
"2026-02-30" is not a calendar date.
Expected digits after the point in "2026-12-06T03:05:01.Z".
Expected Z or an offset such as +02:00 in "2026-12-06T03:05:01+1".
Expected Z or an offset such as +02:00 in "2026-12-06T03:05:01+020:0".
Expected YYYY-MM-DD in "soon".
"#
    );
}

#[test]
fn a_pattern_gives_the_order_of_a_date() {
    let program = r#"
let t := DateTime(2026, 12, 6, 2, 5, 9)
print(datetime.format(t, "%A, %-d %B %Y at %-I:%M %p | %d/%m/%y %a %b %H%M%S %z %% %Q %"))
print(datetime.format(DateTime(2026, 1, 1, 12, 0, 0), "%I %p"), datetime.format(DateTime(2026, 1, 1, 0, 0, 0), "%I %p"))
print([t].map(datetime.format).toList())
print(read("26/Dec/2026:03:10:00 +0100", "%d/%b/%Y:%H:%M:%S %z"))
print(read("5.1.2026", "%d.%m.%Y"), read("Monday january 5, 99", "%A %B %d, %y"))
print(read("12:07 am", "%I:%M %p"), read("12:07 PM", "%I:%M %p"), read("20260105T0304Z", "%Y%m%dT%H%M%z"))
print(read("Sat, 26 Dec 2026 09:30:00 GMT", "%a, %d %b %Y %H:%M:%S %z"), read("09:30 UTC!", "%H:%M %z!"))
print(read("31/02/2026", "%d/%m/%Y"))
print(read("x", "%d"))
print(read("2026-01-01 x", "%Y-%m-%d"))
print(read("1-2", "%d/%m"))
print(read("1 Foo", "%d %b"))
print(read("13 AM", "%H %p"))
print(read("13 AM", "%I %p"))
print(read("1", "%Q"))
"#;
    assert_eq!(
        run(&format!("{SHOW}{program}")),
        r#"Sunday, 6 December 2026 at 2:05 AM | 06/12/26 Sun Dec 020509 +0000 % %Q %
12 PM 12 AM
[2026-12-06T02:05:09Z]
2026-12-26T02:10:00Z
2026-01-05T00:00:00Z 1999-01-05T00:00:00Z
1970-01-01T00:07:00Z 1970-01-01T12:07:00Z 2026-01-05T03:04:00Z
2026-12-26T09:30:00Z 1970-01-01T09:30:00Z
"31/02/2026" is not a calendar date.
Expected the digits of %d at position 0 of "x".
"2026-01-01 x" goes on after "%Y-%m-%d", at position 10.
"1-2" does not fit "%d/%m" at position 1.
Expected an English name for %b at position 2 of "1 Foo".
"13 AM" has an hour that does not go with AM or PM.
%I goes from 1 to 12, not 13, in "13 AM".
"%Q" has no code %Q. The codes are %Y %y %m %B %b %d %A %a %H %I %M %S %p %z %%.
"#
    );
}

#[test]
fn a_date_is_text_in_json_csv_toml_and_sql() {
    let program = r#"import std.csv
import std.datetime
import std.json
import std.sql
import std.toml
record Trip(name : String, start : DateTime, back : Option[DateTime] = None)
let trip := Trip("Rome", DateTime(2026, 12, 6, 2, 5, 9))
let text := json.encode(trip)
print(text)
let again : Trip := json.decode(text)?
print(again == trip)
let old : Trip := json.decode("{\"name\":\"a\",\"start\":{\"year\":2026,\"month\":1,\"day\":2,\"hour\":3,\"minute\":4,\"second\":5},\"back\":\"2026-01-01\"}")?
print(csv.encode([trip, old]).trim())
let wrong : Trip or Error := json.decode("{\"name\":\"a\",\"start\":\"soon\"}")
print(match wrong { Error(e) => e.message(), _ => "?" })
let number : Trip or Error := json.decode("{\"name\":\"a\",\"start\":7}")
print(match number { Error(e) => e.message(), _ => "?" })
let schema : JsonSchema[DateTime] := json.schema()
print(schema.text)
let rows : List[Trip] or Error := csv.decode("name,start,back\nA,2026-01-02,\nB,whenever,\n")
print(match rows { Error(e) => e.message(), v => f"{v}" })
let event : Trip := toml.decode("name = \"x\"\nstart = 2026-05-27T07:32:00.5-07:00\nback = 2026-05-28\n")?
print(json.encode(event))
let db := sql.connect("sqlite::memory:")?
let _ := db.execute("CREATE TABLE trips (name TEXT, start TEXT, back TEXT)")?
let _ := db.execute("INSERT INTO trips VALUES (?, ?, ?)", trip)?
let stored : List[Trip] := sql.decode(db.query("SELECT * FROM trips")?)?
print(stored == [trip])
"#;
    assert_eq!(
        run(program),
        r#"{"name":"Rome","start":"2026-12-06T02:05:09Z","back":null}
true
name,start,back
Rome,2026-12-06T02:05:09Z,
a,2026-01-02T03:04:05Z,2026-01-01T00:00:00Z
JSON at start: Expected YYYY-MM-DD in "soon".
JSON at start: expected DateTime, found a number.
{"type":"string","format":"date-time"}
CSV: row 3, column start: Expected YYYY-MM-DD in "whenever".
{"name":"x","start":"2026-05-27T14:32:00Z","back":"2026-05-28T00:00:00Z"}
true
"#
    );
}
