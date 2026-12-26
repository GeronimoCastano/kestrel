# std.datetime

Calendar dates and times, as Unix seconds, as ISO 8601 text and as the clocks of a
place show them. `zone("Europe/Berlin")` knows when those clocks change.

```kestrel
import std.datetime

let t := datetime.fromUnix(0)
print(datetime.format(t))    // 1970-01-01T00:00:00Z
print(t.year)
print(t.month)
print(t.day)
print(datetime.toUnix(t))    // 0
```

## The DateTime record

| Field | Type | Meaning |
|---|---|---|
| `year` | `Int` | Calendar year. |
| `month` | `Int` | 1 to 12. |
| `day` | `Int` | 1 to 31. |
| `hour` | `Int` | 0 to 23. |
| `minute` | `Int` | 0 to 59. |
| `second` | `Int` | 0 to 59. |

In JSON a `DateTime` is ISO 8601 text, so a field of this type also works in CSV, TOML and SQL.
See [`json.decode`](json.md#the-json-form-of-each-type).

A record literal such as `DateTime(2026, 11, 15, 12, 30, 0)` builds one.

## Converting

### `fromUnix(seconds : Int) : DateTime`

The UTC date and time at a Unix timestamp. Negative values work.

| Argument | Meaning |
|---|---|
| `seconds : Int` | Seconds since 1970-01-01T00:00:00Z. |

### `toUnix(t : DateTime) : Int`

The timestamp of a date and time, read as UTC.

| Argument | Meaning |
|---|---|
| `t : DateTime` | The value to convert. |

### `now() : DateTime`

The current UTC time. It carries `Effects` because it reads the clock.

### `localOffset(seconds : Int) : Int`

How many seconds the computer's local time is ahead of UTC at a Unix timestamp. The
answer follows the rules of that date, so in Berlin it is 7200 in July and 3600 in
December. It carries `Effects` because it reads the system's time zone.

| Argument | Meaning |
|---|---|
| `seconds : Int` | Seconds since 1970-01-01T00:00:00Z. |

```kestrel
let sent := datetime.toUnix(DateTime(2026, 7, 1, 8, 0, 0))
let local := datetime.fromUnix(sent + datetime.localOffset(sent))
print(local.hour)    // 10 in Berlin
```

Ask for the offset of each moment you show. The offset of today is wrong for a
message from the other half of the year.

## Time zones

Keep every moment as a Unix time and turn it into a local time when you show it. A
zone does that for any place:

```kestrel
import std.datetime

let berlin := datetime.zone("Europe/Berlin")?
let newYork := datetime.zone("America/New_York")?

// A meeting on 1 July 2026 at 10:00 in Berlin.
let meeting := berlin.toUnix(DateTime(2026, 7, 1, 10, 0, 0))
print(newYork.at(meeting).hour)     // 4
print(newYork.format(meeting))      // 2026-07-01T04:00:00-04:00
```

### `zone(name : String) : Zone or Error`

The time zone with this name in the time zone database, such as `Europe/Berlin`,
`America/New_York`, `Asia/Tokyo` or `UTC`. It needs `with Effects`, because it reads
the system's own data, which gets new rules with system updates. Read a zone once and
keep it.

| Argument | Meaning |
|---|---|
| `name : String` | The name, with its capital letters. |

It is an Error when the system does not know the name. A small Linux image may have no
zones at all: install the package `tzdata` there. Windows needs version 10 from 2019 or
newer.

### `localZone() : Zone or Error`

The computer's own time zone. Its `name` is what to store for a user, since an offset
alone does not tell when the clocks change.

### Methods of a Zone

| Method | Gives |
|---|---|
| `zone.at(seconds : Int) : DateTime` | What the clocks there show at a Unix time. |
| `zone.toUnix(t : DateTime) : Int` | The Unix time at which the clocks there show `t`. |
| `zone.offset(seconds : Int) : Int` | How many seconds they are ahead of UTC at a Unix time. |
| `zone.format(seconds : Int) : String` | ISO 8601 with the offset, such as `2026-07-01T10:00:00+02:00`. |

Twice a year `toUnix` needs a rule. When the clocks go back, a time comes twice, and you
get the first one. When they go forward, an hour is left out, and a time inside it moves
to after the change:

```kestrel
import std.datetime

let berlin := datetime.zone("Europe/Berlin")?
let skipped := berlin.toUnix(DateTime(2026, 3, 29, 2, 30, 0))
print(berlin.format(skipped))    // 2026-03-29T03:30:00+02:00
let twice := berlin.toUnix(DateTime(2026, 10, 25, 2, 30, 0))
print(berlin.format(twice))      // 2026-10-25T02:30:00+02:00
```

For an event that repeats, add days to the local date and convert each one. A day can
have 23 or 25 hours, so adding 86,400 seconds would move the event by an hour:

```kestrel
import std.datetime

let berlin := datetime.zone("Europe/Berlin")?
for (day in range(3)) {
    let start := datetime.addDays(DateTime(2026, 3, 28, 9, 0, 0), day)
    print(berlin.format(berlin.toUnix(start)))    // 09:00 on each day
}
```

## Arithmetic

### `addSeconds(t : DateTime, seconds : Int) : DateTime`

A new value, `seconds` later.

| Argument | Meaning |
|---|---|
| `t : DateTime` | The starting point. |
| `seconds : Int` | How many seconds to add; negative goes back. |

### `addDays(t : DateTime, days : Int) : DateTime`

A new value, whole days later. Months and leap years are handled.

| Argument | Meaning |
|---|---|
| `t : DateTime` | The starting point. |
| `days : Int` | How many days to add. |

## Reading and writing text

### `format(t : DateTime) : String`

ISO 8601 with the time: `2026-11-15T12:30:00Z`.

| Argument | Meaning |
|---|---|
| `t : DateTime` | The value to write. |

### `format(t : DateTime, pattern : String) : String`

The date in the order that `pattern` gives. [The codes](#the-codes-of-a-pattern) are those of C and
Python, and the names of months and days are English. For the way the people of a country write a
date, see [`std.locale`](locale.md).

| Argument | Meaning |
|---|---|
| `t : DateTime` | The value to write. |
| `pattern : String` | Text with codes such as `%Y`. |

```kestrel
let t := DateTime(2026, 11, 5, 14, 30, 0)
print(datetime.format(t, "%d/%m/%Y"))                 // 05/11/2026
print(datetime.format(t, "%A, %-d %B %Y, %-I:%M %p"))  // Thursday, 5 November 2026, 2:30 PM
```

### `formatDate(t : DateTime) : String`

ISO 8601 with the date only: `2026-11-15`.

| Argument | Meaning |
|---|---|
| `t : DateTime` | The value to write. |

### `parse(text : String) : DateTime or Error`

Reads ISO 8601 text: `2026-11-15`, `2026-11-15T12:30` or `2026-11-15T12:30:00`, with a space or a
`T` between the date and the time. A trailing `Z` or an offset such as `+02:00` is applied and the
result is UTC. A fraction of a second is dropped.

| Argument | Meaning |
|---|---|
| `text : String` | The text to read. |

```kestrel
let t := datetime.parse("2026-11-15T12:30:00+02:00")?
print(t.hour)   // 10
```

### `parse(text : String, pattern : String) : DateTime or Error`

Reads a date in the order that `pattern` gives. The whole text has to fit, and an error says where it
does not. A part that the pattern leaves out is 1970, January, the first day or midnight.

| Argument | Meaning |
|---|---|
| `text : String` | The text to read. |
| `pattern : String` | Text with codes such as `%Y`. |

```kestrel
let day := datetime.parse("5.11.2026", "%d.%m.%Y")?
let hit := datetime.parse("05/Nov/2026:14:30:00 +0100", "%d/%b/%Y:%H:%M:%S %z")?
print(datetime.format(day), datetime.format(hit))  // 2026-11-05T00:00:00Z 2026-11-05T13:30:00Z
```

### The codes of a pattern

| Code | Meaning | Written |
|---|---|---|
| `%Y`, `%y` | The year with four or two digits. `69` to `99` are read as 1969 to 1999. | `2026`, `26` |
| `%m`, `%B`, `%b` | The month as a number, a name or a short name. | `11`, `November`, `Nov` |
| `%d` | The day of the month. | `05` |
| `%A`, `%a` | The day of the week. `parse` reads it and does not check it against the date. | `Thursday`, `Thu` |
| `%H`, `%I`, `%p` | The hour from 0 to 23, the hour from 1 to 12, and AM or PM. | `14`, `02`, `PM` |
| `%M`, `%S` | The minute and the second. | `30`, `00` |
| `%z` | The offset from UTC: `Z`, `GMT`, `UTC`, `+02:00` or `+0200`. `format` writes `+0000`, because a `DateTime` has no zone. | `+0000` |
| `%%` | A percent sign. | `%` |

`%-d` leaves out a leading zero, and so for the other numbers. `parse` reads a number with or without
one. `format` keeps an unknown code as it is written, and `parse` refuses it.

## Calendar facts

### `isLeapYear(year : Int) : Bool`

True for a leap year under the Gregorian rule.

| Argument | Meaning |
|---|---|
| `year : Int` | The year. |

### `daysInMonth(year : Int, month : Int) : Int`

28, 29, 30 or 31.

| Argument | Meaning |
|---|---|
| `year : Int` | The year, for February. |
| `month : Int` | The month, 1 to 12. |

### `dayOfWeek(t : DateTime) : Int`

The weekday, with Monday as `0`.

| Argument | Meaning |
|---|---|
| `t : DateTime` | The date. |

## Notes

- `fromUnix`, `toUnix`, `now`, `format` and `parse` speak UTC. A `DateTime` has no zone of
  its own, so keep the zone or the Unix time beside it.
- Offsets in years before 1970 can differ between systems, because their databases do.
