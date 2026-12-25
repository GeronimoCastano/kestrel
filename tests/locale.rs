//! std.locale: the same texts as ICU for every locale, numbers read back, and the choice of a language.
use kestrel::native::TemporaryDirectory;
use std::process::Command;

fn run(source: &str) -> String {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = directory.path().join("main.kes");
    std::fs::write(&file, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// tools/locale_reference.js writes the expected texts with ICU, the library of Unicode.
#[test]
fn every_locale_writes_what_icu_writes() {
    let shown = run(r#"
import std.datetime.{DateTime}
import std.locale.{DateStyle, locale}
import std.locale.data.{LOCALES}

let day := DateTime(2026, 3, 5, 14, 5, 9)
for (line in LOCALES) {
    let l := locale(line.split("|").at(0))?
    let forms := [l.plural(n, "other", zero = "zero", one = "one", two = "two", few = "few", many = "many")
                  for n in [0, 1, 2, 3, 5, 11, 21, 22, 25, 100, 101, 1000000]]
    print([l.tag, l.number(1234567.891), l.number(-1234), l.percent(0.256),
           l.money(1234.5, "EUR"), l.money(-0.5, "EUR"), l.money(1234567.0, "USD"), l.money(1250.0, "jpy"), l.money(12.5, "CHF"),
           l.date(day, DateStyle.Short), l.date(day), l.date(day, DateStyle.Long), l.date(day, DateStyle.Full),
           l.date(day, DateStyle.MonthDay), l.date(day, DateStyle.Month),
           l.time(day), l.time(day, seconds = true), l.dateTime(day),
           l.relative(-7300), l.relative(5 * 86400), l.relative(-8 * 86400), l.relative(3 * 366 * 86400),
           forms.join(" "), l.firstWeekday().text()].join("|"))
}
"#);
    let expected = include_str!("../testdata/locale_reference.txt");
    assert_eq!(shown.lines().count(), expected.lines().count());
    for (shown, expected) in shown.lines().zip(expected.lines()) {
        assert_eq!(shown, expected);
    }
}

#[test]
fn a_number_reads_back() {
    let shown = run(r#"
import std.locale.{Locale, locale}
import std.locale.data.{LOCALES}

for (line in LOCALES) {
    let l := locale(line.split("|").at(0))?
    for (x in [0.0, 5.0, 1234.5, -1234567.25, 0.125, 99999.0, -0.5, 123456789012.0, 1000.0]) {
        if l.parseNumber(l.number(x))? != x { print(f"{l.tag} {x}") }
    }
}
function read(l : Locale, text : String) : String = match l.parseNumber(text) { Error(_) => "-", value => value.text() }
let de := locale("de")?
print([read(de, t) for t in ["1.234,5", "1234,5", " 12 ", ",5", "5,", "1.234.567"]].join(" "))
// A point is a thousands mark in German. Reading 1.5 as 15 would be ten times too much.
print([read(de, t) for t in ["1.5", "12.34", "1,2,3", "", "-", "x", "1.2345", "--5", "1e5", "1.234,567,8", "1234.567"]].join(" "))
let en := locale("en-IN")?
print([read(en, t) for t in ["12,34,567", "1,234,567", "1,23"]].join(" "))
"#);
    assert_eq!(
        shown,
        "1234.5 1234.5 12.0 0.5 5.0 1234567.0\n- - - - - - - - - - -\n1234567.0 1234567.0 -\n"
    );
}

#[test]
fn rounding_follows_the_digits_that_people_see() {
    let shown = run(r#"
import std.locale.{locale}
let en := locale("en")?
print([en.number(x, 2) for x in [1.005, 0.125, 2.675, 999.996, -0.001, 1.0e21, 0.0000001]].join(" "))
print([en.number(x) for x in [0.0005, 0.0004, 1.0e-9, 1.0 / 0.0, 0.0 / 0.0]].join(" "))
print([en.percent(x, 1) for x in [0.1234, 0.99999, -0.5]].join(" "))
print([en.money(1.0, c) for c in ["USD", "KWD", "KRW", "XYZ"]].join(" ").replace("\u00a0", "_"))
"#);
    assert_eq!(
        shown,
        "1.01 0.13 2.68 1,000.00 0.00 1,000,000,000,000,000,000,000.00 0.00\n\
         0.001 0 0 ∞ NaN\n12.3% 100.0% -50.0%\n$1.00 KWD_1.000 ₩1 XYZ_1.00\n"
    );
}

#[test]
fn a_person_gets_the_first_language_that_the_app_has() {
    let shown = run(r#"
import std.locale.{chooseLocale, locale}
let among := ["en", "de", "zh-Hant"]
print([chooseLocale(w, among).tag for w in [["de-CH", "en"], ["fr-FR", "de"], ["ja"], [], ["zh-TW"], ["zh-CN", "en-US"], ["de_AT.UTF-8"], ["es", "en-GB"]]].join(" "))
print([chooseLocale([w]).tag for w in ["es-PE", "es-ES", "pt-BR", "sr-RS", "sr-Latn-RS", "zh-HK", "zh-Hans-CN", "no", "iw", "tlh", "", "-", "C"]].join(" "))
print([chooseLocale([w]).language for w in ["zh-HK", "pt-PT", "sr-Latn"]].join(" "))
match locale("tlh") { Error(e) => print(e.message()), l => print(l.tag) }
print(locale("ar")?.rightToLeft())
print(locale("de")?.shortWeekdays())
print(locale("pl")?.months()[:2])
"#);
    assert_eq!(
        shown,
        "de-CH de en en zh-Hant en de-AT en-GB\n\
         es-419 es pt sr sr-Latn zh-Hant-HK zh nb he en en en en\n\
         zh-Hant pt sr-Latn\nNo locale for \"tlh\"\ntrue\n\
         [Mo., Di., Mi., Do., Fr., Sa., So.]\n[styczeń, luty]\n"
    );
}
