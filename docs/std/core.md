# std.core

The types and traits every program starts with: the containers, `Option`,
`String`, `Bytes`, `Error`, and the data structures the prelude loads.

```kestrel
let stack := Stack()
stack.push(1)
stack.push(2)
print(stack.peek())    // Some(2)
print(stack.pop())     // Some(2)

let squares := [1, 2, 3, 4].map(x => x * x).filter(x => x > 4).toList()
print(squares)         // [9, 16]

let lookup := Map().put("a", 1)
print(lookup.get("a")) // Some(1)
```

A program does not import this module; the compiler loads the prelude into every
file. `import std.core` only makes the names explicit.

## Data structures

| Type | Methods | Notes |
|---|---|---|
| `Stack[T]` | `push`, `pop`, `peek`, `size`, `isEmpty` | Last in, first out. |
| `Queue[T]` | `enqueue`, `dequeue`, `first`, `size`, `isEmpty` | First in, first out. A `Deque` holds the items, so every operation is fast. |
| `Deque[T]` | `pushFront`, `pushBack`, `popFront`, `popBack`, `first`, `last`, `size`, `isEmpty` | Both ends. |
| `MinHeap[T]` | `push`, `pop`, `peek`, `size`, `isEmpty` | The smallest value comes out first. |
| `MaxHeap[T]` | `push`, `pop`, `peek`, `size`, `isEmpty` | The largest first. |
| `Counter[T]` | `add`, `addAll`, `count`, `distinctCount`, `mostCommon` | Counts occurrences. |
| `BitSet` | `add`, `remove`, `contains`, `size` | A set of small integers, stored as bits. |

`pop`, `peek`, `first` and `last` return `Option`, so an empty container is not a crash.

## List

| Method | Meaning |
|---|---|
| `take(n)`, `drop(n)` | A prefix, or the rest. |
| `takeWhile(pred)`, `dropWhile(pred)` | The same, driven by a predicate. |
| `xs + ys` | Both lists, in order. |
| `inserted(i, value)` | A copy with `value` at place `i`. `xs.filter(x => x != a).inserted(0, a)` moves `a` to the front. |
| `find(pred)`, `findIndex(pred)` | The first match, as `Option`. |
| `count(pred)` | How many values match. |
| `partition(pred)` | Two lists: matches and the rest. |
| `flatMap(f)`, or `xs ≫ f` | Map, then flatten one level: `f` returns a List, or an `Option` whose `None` is left out. |
| `distinct()` | Remove duplicates, keeping the first occurrence. |
| `chunks(n)`, `windows(n)` | Groups of `n`, without or with overlap. |
| `groupBy(key)` | A `Map` from key to the values with that key. |
| `scan(init, f)` | The running accumulation. |
| `sorted()`, `sorted(key = f)` | A sorted copy, ordered by the values or by `f` of each value. |
| `binarySearch(value)` | The position in a sorted list. |

Every other `Iterable` has these methods too: a lazy sequence, a range, an `Array`, a set, a
map, and a class of yours that has `Iterable`.

```kestrel
let words := ["pear", "fig", "apple"]
print(words.filter(w => w.length() > 3).sorted())   // [apple, pear]
print((0..1_000_000_000).find(n => n * n > 50))     // Some(8)
print(Map("a" => 2, "b" => 1).sorted(key = e => e[1]))   // [(b, 1), (a, 2)]
```

`take`, `takeWhile`, `find`, `findIndex` and `contains` stop as soon as they know the answer.
`length` and `count` keep no items. The other methods read all items into a List first.

## Array

| Method | Meaning |
|---|---|
| `append(x)`, `prepend(x)`, `insert(i, x)` | Add an item at the end, the front or an index. |
| `pop()`, `remove(i)` | Take out the last item, or the one at an index, as `Option`. |
| `clear()`, `truncate(n)` | Take out every item, or all after the first `n`. |
| `sort()`, `sort(key = f)`, `reverse()`, `swap(i, j)` | Change the order in place. |

## Maps and sets

| Type | Methods |
|---|---|
| `Map[K, V]` | `get`, `contains`, `put`, `remove`, `keys`, `values`, `entries`, `keep`, `mapValues`, `merge`. `put` and `remove` return a new map. |
| `MutMap[K, V]` | `get`, `contains`, `put`, `update`, `remove`, `clear`, `keys`, `values`, `entries`. |
| `Set[T]` | `contains`, `add`, `remove`, `union`, `intersection`, `difference`, `isSubset`, `isProperSubset`, `isDisjoint`. `add` and `remove` return a new set. |
| `MutSet[T]` | `contains`, `add`, `remove`, `clear`. |
| `SortedSet[T]` | `contains`, `add`, `remove`. Its items come in order. |

## Tensor conversions

A tensor cannot be a `List` or an `Array`, but it can leave the tensor world as
an owned row-major copy. All its other methods live in
[std.numeric.linalg](numeric-linalg.md).

| Method | Returns |
|---|---|
| `toArray()` | `Array[double]`, row-major. |
| `toList()` | `List[double]`, row-major. |

```kestrel
let t := Tensor([1.0, 2.0, 3.0, 4.0], shape = (2, 2))
print(t.toArray())   // [1.0, 2.0, 3.0, 4.0]
print(t.toList())    // [1.0, 2.0, 3.0, 4.0]
```

## Option

| Method | Meaning |
|---|---|
| `map(f)` | Transform the value, if there is one. |
| `flatMap(f)`, or `o ≫ f` | What `f` returns for the value, where `f` returns an Option too. |
| `filter(pred)` | Keep the value only when the predicate holds. |
| `unwrapOr(fallback)` | The value, or a fallback. |
| `unwrapOrElse(f)` | The value, or the result of calling `f`. |
| `orElse(other)` | This option, or another. |
| `okOr(error)` | A value or an `Error`. |

## Map and Set

| Type | Method | Meaning |
|---|---|---|
| `Map` | `get(key)` | `Option[V]`. |
| `Map` | `put(key, value)` | A new map with the pair. |
| `Map` | `keys()`, `values()`, `entries()` | The contents as lists. |
| `Map` | `keep(pred)`, `mapValues(f)` | A filtered or transformed copy. |
| `Map` | `merge(other)` | The pairs of both, the second winning. |
| `Set` | `add(value)`, `remove(value)` | A new set. |
| `Set` | `union(other)`, `intersection(other)`, `difference(other)` | Set algebra. |
| `Set` | `contains(value)`, `length()` | Membership and size. |
| `Set` | `isSubset(other)`, `isProperSubset(other)`, `isDisjoint(other)` | Comparisons. A proper subset is smaller than the other set. |

## String

| Method | Meaning |
|---|---|
| `length()` | Characters, not bytes. |
| `byteLength()`, `bytes()` | The UTF-8 bytes. |
| `slice(start, end)`, `text[start:end]` | By character position. A negative position counts from the end. |
| `trim()`, `toUpper()`, `toLower()` | A copy without outer whitespace, or in one case. |
| `contains(part)`, `replace(old, new)` | Search and replace. |
| `byteSlice(start, end)`, `byteAt(i)` | By byte position. `byteSlice` stops the program when it would cut a character. |
| `checkedByteSlice(start, end)` | The same as `Option`: `None` instead of a stop. |
| `byteFind(part, from = 0)` | The byte where `part` begins, as `Option`. |
| `byteOffset(i)`, `charOffset(b)` | The byte of a character, and the character of a byte. |
| `isBoundary(b)`, `byteFloor(b)` | Whether a cut at a byte is safe, and the last safe one at or before it. |
| `chars()`, `graphemes()` | Characters, or what a reader sees as one character. |
| `graphemeLength()` | The number of visible characters. `length()` counts code points: 👍🏽 is 1 here and 2 there. |
| `split(separator)`, `lines()`, `words()` | Splitting. |
| `padStart(n, fill)`, `padEnd(n, fill)` | Padding. |
| `reversed()`, `ord()` | A reversed copy, and the code point. `97.chr()` is the character of a code point. |
| `nextCharBoundary(i)`, `nextGraphemeBoundary(i)` | The next safe cut. |

## Bytes

| Method | Meaning |
|---|---|
| `length()`, `isEmpty()` | Size. |
| `get(i)`, `at(i)` | One byte. |
| `slice(start, end)` | A range. |
| `index(part)`, `index(part, from)` | `Some` with the place where `part` starts, at `from` or later. |
| `concat(other)` | Both, in order. |
| `toList()` | The bytes as `Int`s. |
| `toHex()` | Hexadecimal text. |
| `decodeUtf8()` | Text, or an error. |

## Error

| Method | Gives |
|---|---|
| `message()` | The words for a person: `cannot read notes.txt`. |
| `text()`, and an Error in an f-string | The case with its words, for a log: `RuntimeError.Io("cannot read notes.txt")`. |
| `context(words)` | The same failure with `words: ` in front. The original stays inside. |
| `cause()` | `Some` with the original, when the Error has a context. |

```kestrel
function load() : String or Error = RuntimeError.Io("no such file")

match load() {
    Error(e) => {
        let wrapped := e.context("opening the notes")
        print(wrapped.message())
        print(f"{wrapped}")
    },
    text => print(text),
}
```

```text
opening the notes: no such file
opening the notes: RuntimeError.Io("no such file")
```

`RuntimeError` is the standard set of runtime failures: `RuntimeError.Io`,
`RuntimeError.Python`, and the rest. `message()` leaves out its case. A case of your own enum
keeps its name, as in `ShopError.SoldOut("milk")`; write a `match` to give it other words.

## Traits

| Trait | Meaning |
|---|---|
| `Equals` | `equals(other)`. |
| `Comparable` | An order. |
| `Iterable`, `Iterator` | What `for` uses. |
| `Text` | `text()` for printing. |
| `Multipliable`, `RightMultipliable` | `*` with a scalar on either side. |
| `Box` | Wraps a value that a heterogeneous list can hold. |

## Notes

- `xs[i]` reads an item of a `List` or an `Array` and stops the program when there is none.
  `xs.get(i)` returns an `Option`.
- The prelude is part of the compiler, not a file you install.
