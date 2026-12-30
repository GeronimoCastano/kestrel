# std.regex.backtrack

The patterns that [std.regex](regex.md) refuses: lookahead, lookbehind, atomic groups, back references,
subexpression calls and `\G`. It reads the syntax of Oniguruma, which TextMate grammars are written in,
and most patterns of Perl, Python and JavaScript.

```kestrel
import std.regex.backtrack

let price := backtrack.compile("(?<=\\$)\\d+")?
match price.find("cost: $12") {
    Some(m) => print(m.text),    // 12
    None => print("no price"),
}
```

A search may take time that grows fast with the text. A place that costs more than two million steps
counts as one without a match. Use `std.regex` for a pattern that someone else wrote: its time is linear.

## Functions

### `compile(pattern : String, ignoreCase : Bool = false) : Backtracking or Error`

Builds a matcher. A malformed pattern returns an error that names the problem.

## Backtracking

| Method | Meaning |
|---|---|
| `find(text : String, fromByte : Int = 0) : Option[Match]` | The first match at or after a byte. |
| `isMatch(text : String) : Bool` | Whether the pattern matches anywhere. |
| `findAll(text : String) : List[Match]` | Every match that does not overlap the one before. |
| `replace(text : String, with_ : (Match) -> String) : String` | Every match replaced by what the function gives for it. |

A `Match` is the one of `std.regex`.

## Patterns

A highlighter tries many patterns on the same line. `Patterns` keeps them compiled together, and it does
not look again for what a search already learned about the line. Places count bytes of UTF-8.

```kestrel
let patterns := backtrack.Patterns()
let words := patterns.join([patterns.add("\\b(?:if|else)\\b"), patterns.add("\\d+")])
patterns.over("if 42")
print(patterns.scan(words, 0), patterns.starts, patterns.ends)    // 0 [0] [2]
print(patterns.scan(words, 2), patterns.starts, patterns.ends)    // 1 [3] [5]
```

| Method | Meaning |
|---|---|
| `add(pattern : String, ignoreCase : Bool = false) : Int` | Compiles a pattern and gives its number, or -1 when it is wrong. `problem` says why. |
| `join(ids : List[Int]) : Int` | Several patterns that are searched together. |
| `over(text : String) : void` | The line to search. |
| `scan` | The first match of a joined set from a byte on: which pattern of the set, or -1. The earliest place wins, then the first pattern. |
| `groupsOf(pattern : String, text : String) : List[String]` | The groups of the first match, the whole match first. |

`starts` and `ends` hold where each group of the last match begins and ends, or -1.
