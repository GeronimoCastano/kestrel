//! Time zones of std.datetime. The system's own data answers, so these are facts that every
//! recent version of it holds.
use kestrel::native::TemporaryDirectory;
use std::process::Command;

fn run(source: &str, zone: Option<&str>) -> String {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = directory.path().join("main.kes");
    std::fs::write(&file, format!("import std.datetime\n{source}")).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrel"));
    if let Some(zone) = zone {
        command.env("TZ", zone);
    }
    let output = command.arg("run").arg(&file).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_place_has_its_own_clock_on_each_day() {
    let text = run(
        r#"
let summer := datetime.toUnix(DateTime(2026, 7, 1, 8, 0, 0))
let winter := datetime.toUnix(DateTime(2026, 1, 1, 8, 0, 0))
for (name in ["UTC", "Europe/Berlin", "America/New_York", "Asia/Kolkata", "Asia/Tokyo", "Australia/Lord_Howe", "America/St_Johns", "Europe/Dublin"]) {
    let place := datetime.zone(name)?
    print(f"{place.name} {place.format(winter)} {place.format(summer)}")
}
let berlin := datetime.zone("Europe/Berlin")?
print(berlin.at(summer))
print(berlin.offset(summer))
// The rule for the last known year goes on, also after the 400 years that are written out.
for (year in [1985, 2050, 2399, 2438, 2500, 9999]) {
    print(berlin.offset(datetime.toUnix(DateTime(year, 7, 1, 0, 0, 0))) - berlin.offset(datetime.toUnix(DateTime(year, 12, 24, 0, 0, 0))))
}
"#,
        None,
    );
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            "UTC 2026-01-01T08:00:00+00:00 2026-07-01T08:00:00+00:00",
            "Europe/Berlin 2026-01-01T09:00:00+01:00 2026-07-01T10:00:00+02:00",
            "America/New_York 2026-01-01T03:00:00-05:00 2026-07-01T04:00:00-04:00",
            "Asia/Kolkata 2026-01-01T13:30:00+05:30 2026-07-01T13:30:00+05:30",
            "Asia/Tokyo 2026-01-01T17:00:00+09:00 2026-07-01T17:00:00+09:00",
            "Australia/Lord_Howe 2026-01-01T19:00:00+11:00 2026-07-01T18:30:00+10:30",
            "America/St_Johns 2026-01-01T04:30:00-03:30 2026-07-01T05:30:00-02:30",
            "Europe/Dublin 2026-01-01T08:00:00+00:00 2026-07-01T09:00:00+01:00",
            "DateTime(year = 2026, month = 7, day = 1, hour = 10, minute = 0, second = 0)",
            "7200",
            "3600",
            "3600",
            "3600",
            "3600",
            "3600",
            "3600",
        ]
    );
}

#[test]
fn a_local_time_becomes_one_moment_when_the_clocks_change() {
    let text = run(
        r#"
let berlin := datetime.zone("Europe/Berlin")?
for ((month, day, hour, minute) in [(3, 29, 1, 59), (3, 29, 2, 0), (3, 29, 2, 30), (3, 29, 3, 0), (10, 25, 1, 59), (10, 25, 2, 30), (10, 25, 3, 0)]) {
    print(berlin.format(berlin.toUnix(DateTime(2026, month, day, hour, minute, 0))))
}
// The moments around both changes, and back.
let change := datetime.toUnix(DateTime(2026, 10, 25, 1, 0, 0))
print(berlin.format(change - 1))
print(berlin.format(change))
print(datetime.toUnix(datetime.parse(berlin.format(change))?) == change)
// Samoa left out a whole day in 2011.
let samoa := datetime.zone("Pacific/Apia")?
print(samoa.format(samoa.toUnix(DateTime(2011, 12, 29, 23, 59, 59))))
print(samoa.format(samoa.toUnix(DateTime(2011, 12, 29, 23, 59, 59)) + 1))
print(samoa.format(samoa.toUnix(DateTime(2011, 12, 30, 12, 0, 0))))
"#,
        None,
    );
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            "2026-03-29T01:59:00+01:00",
            "2026-03-29T03:00:00+02:00",
            "2026-03-29T03:30:00+02:00",
            "2026-03-29T03:00:00+02:00",
            "2026-10-25T01:59:00+02:00",
            "2026-10-25T02:30:00+02:00",
            "2026-10-25T03:00:00+01:00",
            "2026-10-25T02:59:59+02:00",
            "2026-10-25T02:00:00+01:00",
            "true",
            "2011-12-29T23:59:59-10:00",
            "2011-12-31T00:00:00+14:00",
            "2011-12-31T12:00:00+14:00",
        ]
    );
}

#[test]
fn an_unknown_zone_is_an_error() {
    let text = run(
        r#"
for (name in ["", "Europe", "europe/berlin", "Mars/Base", "../../etc/passwd", "/etc/passwd", "zone.tab", "Europe/Berlin\u0000", "Größe/x"]) {
    match datetime.zone(name) { Error(e) => print(e.message().endsWith("A name looks like Europe/Berlin.")), _ => print("wrong " + name) }
}
"#,
        None,
    );
    assert_eq!(text, "true\n".repeat(9));
}

#[test]
fn the_computer_knows_its_own_zone() {
    let source = r#"
let mine := datetime.localZone()?
let now := datetime.toUnix(datetime.now())
print(mine.offset(now) == datetime.localOffset(now))
print(mine.name)
"#;
    assert!(run(source, None).starts_with("true\n"));
    // Windows takes its zone from the settings only.
    if cfg!(unix) {
        assert_eq!(run(source, Some("Asia/Tokyo")), "true\nAsia/Tokyo\n");
        assert_eq!(run(source, Some(":America/Lima")), "true\nAmerica/Lima\n");
    }
}
