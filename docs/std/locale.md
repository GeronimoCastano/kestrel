# std.locale

Numbers, dates and amounts as each language writes them, the right form of a word after
a count, and the best language for a person. The data covers 107 locales in 80 languages. It
comes from Unicode and is part of your program, so every computer gives the same text.

```kestrel
import std.datetime.{DateTime}
import std.locale.{DateStyle, locale}

let de := locale("de-DE")?
let day := DateTime(2026, 12, 25, 14, 5, 0)

print(de.number(1234567.891))            // 1.234.567,891
print(de.money(12.5, "EUR"))             // 12,50 €
print(de.percent(0.256))                 // 26 %
print(de.date(day))                      // 25.12.2026
print(de.date(day, DateStyle.Long))      // 25. Dezember 2026
print(de.time(day))                      // 14:05
print(de.relative(-7200))                // vor 2 Stunden
```

The space before `€` and `%` is one that does not break a line, as Unicode asks.

## Finding a locale

### `locale(tag : String) : Locale or Error`

The locale of a tag such as `de`, `pt-BR` or `zh-Hant`. `de_CH.UTF-8` works too. A country without data of its
own gives its language, so `de-LU` gives `de`. An unknown language is an `Error`.

### `chooseLocale(wanted : List[String], among : List[String] = []) : Locale`

The best locale for a person. When nothing matches, it is the first of `among`, or English.

| Argument | Meaning |
|---|---|
| `wanted : List[String]` | The person's languages with the favourite first. In Kestrel UI this is `ui.languages`; on a server it comes from the `Accept-Language` header. |
| `among : List[String]` | The languages that your texts have. Empty takes any language. |

The locale keeps the person's country. A Swiss gets German texts with Swiss numbers:

```kestrel
import std.locale.{chooseLocale}

let l := chooseLocale(["de-CH", "fr"], among = ["en", "de"])
print(l.tag)                             // de-CH
print(l.language)                        // de
print(l.number(12500.5))                 // 12'500.5
```

## Translating an app

Put every text of the app into a record, with one value for each language. A text that needs a name or a count is
a function. A translation that leaves a text out does not compile.

```kestrel
import std.locale.{Locale, chooseLocale}

record Texts(title : String, notes : (l : Locale, n : Int) -> String)

let ENGLISH := Texts(
    title = "My notes",
    notes = (l, n) => l.plural(n, one = "1 note", other = f"{l.number(n)} notes"),
)
let GERMAN := Texts(
    title = "Meine Notizen",
    notes = (l, n) => l.plural(n, one = "1 Notiz", other = f"{l.number(n)} Notizen"),
)

let l := chooseLocale(["de-AT"], among = ["en", "de"])
let t := match l.language { "de" => GERMAN, _ => ENGLISH }
print(t.title)                           // Meine Notizen
print(t.notes(l, 3))                     // 3 Notizen
```

## The methods of a Locale

| Method | Meaning |
|---|---|
| `number(value : Int)` | A whole number with its thousands apart. |
| `number(value : double)` | A number with up to three digits after the point. |
| `number(value : double, digits : Int)` | A number with that many digits after the point. |
| `percent(value : double, digits : Int = 0)` | A share of one as a percentage: `0.5` gives `50%`. |
| `money(value : double, currency : String)` | An amount. `currency` is a code such as `EUR`, which also gives the number of digits: none for the yen, three for the Kuwaiti dinar. |
| `parseNumber(text : String) : double or Error` | The number that a person typed. |
| `date(day : DateTime, style : DateStyle = DateStyle.Medium)` | A date. |
| `time(at : DateTime, seconds : Bool = false)` | A time of day, with 12 or 24 hours. |
| `dateTime(at : DateTime, style : DateStyle = DateStyle.Medium)` | A date and its time of day. |
| `relative(seconds : Int)` | How far away a moment is. A negative number is in the past. |
| `plural(count : Int, other, zero, one, two, few, many)` | The text that goes with a count. |
| `months()`, `weekdays()`, `shortWeekdays()` | The names for a calendar. The weekdays start with Monday, as `dayOfWeek` counts them. |
| `firstWeekday() : Int` | The day that a week starts with: 0 for Monday, 6 for Sunday. |
| `rightToLeft() : Bool` | Whether the script runs from right to left. |

`tag` is the name of the locale, such as `de-CH`. `language` is the name without the country, such as `de`.

### Rounding

A half rounds away from zero, on the digits that `print` shows: `en.number(1.005, 2)` gives `1.01`. An f-string
rounds the binary value, so `f"{1.005:.2f}"` gives `1.00`.

### Reading a number

`parseNumber` takes the marks of the language. `1.234,5` is a number in German, and `1.5` is an `Error` there,
because a point parts the thousands and `1.5` could mean one and a half.

### Date styles

| Style | English | German |
|---|---|---|
| `Short` | `12/25/26` | `25.12.26` |
| `Medium` | `Dec 25, 2026` | `25.12.2026` |
| `Long` | `December 25, 2026` | `25. Dezember 2026` |
| `Full` | `Friday, December 25, 2026` | `Freitag, 25. Dezember 2026` |
| `MonthDay` | `Dec 25` | `25. Dez.` |
| `Month` | `December 2026` | `Dezember 2026` |

A `DateTime` has no zone. For a moment in a person's zone, use `zone(...)?.at(seconds)` from `std.datetime`.

### Plural forms

English has `one` and `other`. Polish also has `few` and `many`, Arabic has all six, and Japanese has only
`other`. Give the forms that the language has; a form that you leave out gives `other`.

```kestrel
import std.locale.{locale}

let pl := locale("pl")?
print([pl.plural(n, one = "plik", few = "pliki", many = "plików", other = "pliku") for n in [1, 3, 5, 22]].join(" "))
// plik pliki plików pliki
```
