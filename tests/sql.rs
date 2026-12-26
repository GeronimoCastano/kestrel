//! std.sql: SQLite in memory and in temporary files, and PostgreSQL when
//! KESTREL_TEST_POSTGRES holds the address of a database these tests may change.
use std::path::Path;
use std::process::{Command, Output};

fn run_in(folder: &Path, source: &str) -> Output {
    let file = folder.join("main.kes");
    std::fs::write(&file, source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .current_dir(folder)
        .output()
        .unwrap()
}

/// The standard output of a program that must succeed.
fn stdout(source: &str) -> String {
    let folder = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    text(run_in(folder.path(), source))
}

fn text(output: Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    // A library that writes its own notices would show them to an app's users.
    assert!(stderr.is_empty(), "{stderr}");
    String::from_utf8(output.stdout)
        .unwrap()
        .replace("\r\n", "\n")
}

/// What both databases must do alike. ADDRESS is replaced.
const SHARED: &str = r#"
import std.json
import std.sql

enum Kind {
    Food
    Travel
}

record Trip(
    id : Int,
    title : String,
    unitPrice : double,
    kind : Kind = Kind.Food,
    paid : Bool = false,
    note : Option[String] = None,
    tags : List[String] = [],
    extra : Json = JNull,
)

function message[T](value : T or Error) : String = match value { Error(e) => e.message(), _ => "fine" }

// Records, tuples and single values in both directions.
function typed(db : Database) : void or Error with Effects {
    db.execute("DROP TABLE IF EXISTS trips")?
    db.execute("CREATE TABLE trips (id BIGINT, title TEXT, unit_price DOUBLE PRECISION, kind TEXT, paid BOOLEAN, note TEXT, tags TEXT, extra TEXT)")?
    let insert := "INSERT INTO trips VALUES (?, ?, ?, ?, ?, ?, ?, ?)"
    let first := Trip(1, "a'; DROP TABLE trips; --", 2.0, Kind.Travel, true, Some(""), ["x", "y,z"], JObject([("n", JNumber(1.0))]))
    let second := Trip(9007199254740993, "", 0.1)
    print(db.execute(insert, first)?, db.execute(insert, second)?)
    let all : List[Trip] := sql.decode(db.query("SELECT * FROM trips ORDER BY id")?, snakeCase = true)?
    print(all == [first, second])
    let titles : List[String] := sql.decode(db.query("SELECT title FROM trips WHERE id = ?", 1)?)?
    print(titles)
    let pairs : List[(Int, Option[String])] := sql.decode(db.query("SELECT id, note FROM trips WHERE id IN (?, ?) ORDER BY id", [9007199254740993, 1])?)?
    print(pairs)
    let none : List[Trip] := sql.decode(db.query("SELECT * FROM trips WHERE unit_price > ? AND title <> ?", (5.0, "b"))?)?
    print(none)
    let wrong : List[(Int, String)] or Error := sql.decode(db.query("SELECT id, note FROM trips ORDER BY id")?)
    print(message(wrong))
    let named : List[Trip] or Error := sql.decode(db.query("SELECT id, title FROM trips")?)
    print(message(named))
    let words : List[Int] or Error := sql.decode(db.query("SELECT title FROM trips WHERE id = 1")?)
    print(message(words))
    let two : List[Int] or Error := sql.decode(db.query("SELECT id, title FROM trips")?)
    print(message(two))
    let mixed : List[Int] or Error := sql.decode(db.query("SELECT 1 AS a")? + db.query("SELECT 2 AS b")?)
    print(message(mixed))
    print(message(db.execute(insert, (1, 2))))
    // The result of the call tells the closure that `?` may return an Error.
    let later := () => db.execute("UPDATE trips SET id = ?", parseInt("7")?)
    print(later()?)
    let _ := db.execute("DROP TABLE trips")?
}

function addOne(db : Database) : void or Error with Effects {
    let _ := db.transaction(tx => tx.execute("UPDATE jobs SET cents = cents + ?", [Integer(1)]))?
}

function start() : void or Error with Effects {
    let db := sql.connect("ADDRESS", connections = 4, timeoutMs = 20000)?
    db.execute("DROP TABLE IF EXISTS jobs; DROP TABLE IF EXISTS kestrel_schema")?
    let steps := [
        "CREATE TABLE jobs (id BIGINT PRIMARY KEY, name TEXT, cents BIGINT, w DOUBLE PRECISION, ok BOOLEAN)",
        "ALTER TABLE jobs ADD COLUMN note TEXT",
    ]
    print(db.migrate(steps[0:1])?)
    print(db.migrate(steps)?)
    print(db.migrate(steps)?)
    match db.migrate(steps[0:1]) { Error(_) => print("newer"), n => print(n) }
    print(db.execute(
        "INSERT INTO jobs (id, name, cents, w, ok) VALUES (?, ?, ?, ?, ?)",
        [Integer(1), SqlValue.Text("O'Neil'); DROP TABLE jobs; -- ? Zoë"), Integer(9007199254740993), Real(0.1), Boolean(true)],
    )?)
    let row := db.query("SELECT *, 'a?b' AS q /* ? */ FROM jobs WHERE id = ? -- why?", [Integer(1)])?[0]
    print(row.text("name")?)
    print(row.int("cents")?)
    print(row.real("w")? == 0.1)
    print(row.bool("ok")?)
    print(row.get("note")?)
    print(row.text("q")?)
    match row.text("note") { Error(_) => print("NULL refused"), value => print(value) }
    match row.int("name") { Error(_) => print("not a number"), value => print(value) }
    match row.get("absent") { Error(_) => print("no column"), value => print(value) }
    print(db.query("SELECT id FROM jobs WHERE id = ?", [Integer(7)])?.length())

    // The second statement fails, so the first one must not stay.
    let refused := db.transaction(tx => {
        tx.execute("UPDATE jobs SET cents = ?", [Integer(5)])?
        tx.execute("INSERT INTO jobs (id) VALUES (?)", [Integer(1)])
    })
    match refused { Error(_) => print("rolled back"), n => print(n) }
    print(db.query("SELECT cents FROM jobs")?[0].int("cents")?)
    let nested := db.transaction(tx => tx.transaction(again => again.execute("DELETE FROM jobs")))
    match nested { Error(_) => print("no nesting"), n => print(n) }

    // A refused commit must not leave its transaction open for the changes that follow.
    db.execute("DROP TABLE IF EXISTS owned; DROP TABLE IF EXISTS owners")?
    db.execute("CREATE TABLE owners (id BIGINT PRIMARY KEY); CREATE TABLE owned (id BIGINT REFERENCES owners (id) DEFERRABLE INITIALLY DEFERRED)")?
    let late := db.transaction(tx => tx.execute("INSERT INTO owned VALUES (9)"))
    match late { Error(_) => print("commit refused"), n => print(n) }
    print(db.transaction(tx => tx.execute("INSERT INTO owners VALUES (1)"))?)
    print(db.query("SELECT id FROM owned")?.length())
    db.execute("DROP TABLE owned; DROP TABLE owners")?

    db.execute("UPDATE jobs SET cents = 0")?
    scope {
        for (i in 0..40) {
            spawn addOne(db)
        }
    }?
    print(db.query("SELECT cents FROM jobs")?[0].int("cents")?)
    db.execute("DROP TABLE jobs")?
    typed(db)?
    db.close()
    match db.query("SELECT 1") { Error(_) => print("closed"), _ => print("open") }
}
start()?
"#;

const SHARED_OUTPUT: &str = "1\n2\n2\nnewer\n1\nO'Neil'); DROP TABLE jobs; -- ? Zoë\n9007199254740993\ntrue\ntrue\nNone\na?b\nNULL refused\nnot a number\nno column\n0\nrolled back\n9007199254740993\nno nesting\ncommit refused\n1\n0\n40\n\
1 1\ntrue\n[a'; DROP TABLE trips; --]\n[(1, Some()), (9007199254740993, None)]\n[]\n\
std.sql: row 2, column note: expected String, found null.\n\
std.sql: the column \"unitPrice\" is missing\n\
std.sql: row 1, column title: \"a'; DROP TABLE trips; --\" is not a whole number\n\
std.sql: the result has 2 columns, and 1 are expected\n\
std.sql: these rows come from different queries\n\
std.sql: the statement has 8 `?` but the call gives 2 values\n2\nclosed\n";

#[test]
fn sqlite_runs_the_shared_program() {
    assert_eq!(
        stdout(&SHARED.replace("ADDRESS", "sqlite::memory:")),
        SHARED_OUTPUT
    );
}

#[test]
fn postgres_runs_the_shared_program() {
    let Ok(address) = std::env::var("KESTREL_TEST_POSTGRES") else {
        eprintln!("skipped: KESTREL_TEST_POSTGRES is not set");
        return;
    };
    assert_eq!(stdout(&SHARED.replace("ADDRESS", &address)), SHARED_OUTPUT);
}

#[test]
fn postgres_copies_that_start_together_run_each_step_once() {
    let Ok(address) = std::env::var("KESTREL_TEST_POSTGRES") else {
        eprintln!("skipped: KESTREL_TEST_POSTGRES is not set");
        return;
    };
    // A schema of its own, since another test uses the same tables at the same time.
    let source = r#"
import std.sql

function start(db : Database) : void or Error with Effects {
    let _ := db.migrate(["CREATE TABLE race (id BIGINT)", "INSERT INTO race VALUES (1)"])?
}

let db := sql.connect("ADDRESS?options=-csearch_path%3Dkestrel_race", connections = 8)?
db.execute("DROP SCHEMA IF EXISTS kestrel_race CASCADE; CREATE SCHEMA kestrel_race")?
for (_ in 0..10) {
    db.execute("DROP TABLE IF EXISTS race; DROP TABLE IF EXISTS kestrel_schema")?
    scope {
        for (_i in 0..8) { spawn start(db) }
    }?
    if db.query("SELECT id FROM race")?.length() != 1 { print("a step ran twice") }
}
db.execute("DROP SCHEMA kestrel_race CASCADE")?
print("done")
"#
    .replace("ADDRESS", &address);
    assert_eq!(stdout(&source), "done\n");
}

#[test]
fn postgres_replaces_a_broken_connection_and_keeps_bytes() {
    let Ok(address) = std::env::var("KESTREL_TEST_POSTGRES") else {
        eprintln!("skipped: KESTREL_TEST_POSTGRES is not set");
        return;
    };
    let source = r#"
import std.sql

function start() : void or Error with Effects {
    let db := sql.connect("ADDRESS", connections = 1)?
    let other := sql.connect("ADDRESS", connections = 1)?
    let pid := db.query("SELECT pg_backend_pid() AS pid")?[0].int("pid")?
    other.query("SELECT pg_terminate_backend(?::int)", [Integer(pid)])?
    // The server closes the connection a moment later.
    other.query("SELECT pg_sleep(0.3)")?
    print(db.query("SELECT 7 AS n")?[0].int("n")?)
    print(db.query("SELECT ?::bytea AS raw", [Blob(Bytes([0, 255, 92])?)])?[0].bytes("raw")?.toHex())
    print(db.query("SELECT E'it\\'s ?' AS a, E'a''b\\'c ?' AS e, $tag$ ? $tag$ AS b, '[1]'::jsonb ?? '1' AS c, ? AS d", [SqlValue.Text("x")])?[0].text("d")?)
    // A transaction left open by hand must not reach the next caller.
    db.execute("BEGIN")?
    print(db.query("SELECT now() = statement_timestamp() AS fresh")?[0].bool("fresh")?)
}
start()?
"#;
    assert_eq!(
        stdout(&source.replace("ADDRESS", &address)),
        "7\n00ff5c\nx\ntrue\n"
    );
}

#[test]
fn a_sqlite_file_keeps_its_rows_and_its_version() {
    let folder = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let source = r#"
import std.sql

function start() : void or Error with Effects {
    let db := sql.connect("sqlite:shop.db")?
    db.migrate(["CREATE TABLE seen (id INTEGER PRIMARY KEY, raw BLOB)"])?
    db.execute("INSERT INTO seen (raw) VALUES (?)", [Blob(Bytes([0, 1, 255])?)])?
    let rows := db.query("SELECT id, raw FROM seen ORDER BY id")?
    print(rows.length())
    print(rows[0].bytes("raw")?.toHex())
}
start()?
"#;
    assert_eq!(text(run_in(folder.path(), source)), "1\n0001ff\n");
    assert_eq!(text(run_in(folder.path(), source)), "2\n0001ff\n");
}

#[test]
fn a_failed_migration_step_changes_nothing() {
    let source = r#"
import std.sql

function start() : void or Error with Effects {
    let db := sql.connect("sqlite::memory:")?
    let broken := db.migrate(["CREATE TABLE a (n INTEGER)", "CREATE TABLE b (n INTEGER); CREATE TABLE a (n INTEGER)"])
    match broken { Error(_) => print("stopped"), n => print(n) }
    for (row in db.query("SELECT name FROM sqlite_master")?) { print(row.text("name")?) }
    print(db.migrate(["CREATE TABLE a (n INTEGER)", "CREATE TABLE c (n INTEGER)"])?)
}
start()?
"#;
    assert_eq!(stdout(source), "stopped\na\n2\n");
}

#[test]
fn wrong_use_is_an_error_and_runs_nothing() {
    let source = r#"
import std.sql

function refusal(result : Int or Error) : void with Effects = match result {
    Error(e) => print(e),
    n => print(f"ran {n}"),
}

function start() : void or Error with Effects {
    match sql.connect("mysql://root:secret@host/db") { Error(e) => print(e), _ => print("opened") }
    match sql.connect("sqlite:") { Error(e) => print(e), _ => print("opened") }
    match sql.connect("sqlite::memory:", connections = 0) { Error(e) => print(e), _ => print("opened") }
    let db := sql.connect("sqlite::memory:")?
    db.execute("CREATE TABLE t (n INTEGER)")?
    refusal(db.execute("INSERT INTO t VALUES (?)"))
    refusal(db.execute("INSERT INTO t VALUES (?)", [Integer(1), Integer(2)]))
    refusal(db.execute("INSERT INTO t VALUES (?); DELETE FROM t", [Integer(1)]))
    refusal(db.execute("INSERT INTO t VALUES (?)", [Real(0.0 / 0.0)]))
    refusal(db.execute("INSERT INTO t VALUES (?)", [SqlValue.Text("a\u0000b")]))
    print(db.query("SELECT count(*) AS n FROM t")?[0].int("n")?)
}
start()?
"#;
    let output = stdout(source);
    assert!(!output.contains("secret"), "{output}");
    assert!(!output.contains("ran "), "{output}");
    assert!(!output.contains("opened"), "{output}");
    assert!(output.ends_with("\n0\n"), "{output}");
}

#[test]
fn a_program_without_std_sql_carries_no_database_code() {
    let folder = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let (file, emitted) = (folder.path().join("main.kes"), folder.path().join("main.c"));
    std::fs::write(&file, "print(1)\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["build", "--emit-c"])
        .arg(&emitted)
        .arg(&file)
        .output()
        .unwrap();
    assert!(output.status.success());
    let c = std::fs::read_to_string(&emitted).unwrap();
    assert!(!c.contains("k_sql_") && !c.contains("sqlite"));
}

/// A server that takes the first bytes of a connection and refuses encryption.
#[cfg(unix)]
fn plain_postgres() -> (u16, std::sync::mpsc::Receiver<Vec<u8>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (send, seen) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut head = [0; 8];
            if stream.read_exact(&mut head).is_ok() {
                let _ = stream.write_all(b"N");
                let _ = send.send(head.to_vec());
            }
        }
    });
    (port, seen)
}

#[cfg(unix)]
#[test]
fn postgres_on_another_computer_must_prove_who_it_is() {
    let (port, seen) = plain_postgres();
    // 0.0.0.0 reaches this computer, and it is none of the names for it.
    let ask = |ending: &str| {
        stdout(&format!(
            "import std.sql\nmatch sql.connect(\"postgres://ana:secret@0.0.0.0:{port}/shop{ending}\") {{ Error(e) => print(e), _ => print(\"open\") }}\n"
        ))
    };
    let answer = ask("");
    if answer.contains("KESTREL_LIBPQ") {
        eprintln!("skipped: libpq is not installed");
        return;
    }
    assert!(answer.contains("?sslmode=disable"), "{answer}");
    assert!(!answer.contains("secret"), "{answer}");
    // The code of a request for encryption, 80877103.
    assert_eq!(seen.recv().unwrap()[4..], [0x04, 0xd2, 0x16, 0x2f]);
    // Version 3 of the protocol in the open, because the address asks for that.
    let answer = ask("?sslmode=disable");
    assert!(!answer.contains("another computer"), "{answer}");
    assert_eq!(seen.recv().unwrap()[4..], [0, 3, 0, 0]);
}
