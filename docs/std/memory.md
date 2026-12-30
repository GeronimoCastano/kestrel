# std.memory

Exchanging the values of two places, and the arena types. An `Arena` allocates values and hands out `ArenaRef` handles
that stay valid while the arena is alive.

```kestrel
import std.memory

let mut arena := Arena()
let handle := arena.insert(1)
let same := handle == handle
print(same)      // true
```

## The types

| Type | Meaning |
|---|---|
| `Arena` | A typed region that owns the values inserted into it. |
| `ArenaRef` | A handle to a value inside an arena. |

## Functions

### `swap(mut a : T, mut b : T) : void`

Exchanges the values of two places without a copy. The places must be different: two fields, two
variables, or the items at two indexes.

```kestrel
import std.memory

let mut left := [1].toArray()
let mut right := [2, 3].toArray()
memory.swap(left, right)
print(left, right)       // [2, 3] [1]
```

### `replace(mut place : T, move value : T) : T`

Puts a value in a place and gives the one that was there. A class value inside another one has no
other way out.

```kestrel
let old := memory.replace(left, [9].toArray())
print(old, left)         // [2, 3] [9]
```

## Methods of an arena

### `insert(value : T) : ArenaRef[T]`

Stores a value and returns a handle to it. The arena must be `mut`.

| Argument | Meaning |
|---|---|
| `value : T` | The value to store. |

### `replace(handle : ArenaRef[T], value : T) : void`

Writes a new value through a handle.

| Argument | Meaning |
|---|---|
| `handle : ArenaRef[T]` | The slot to change. |
| `value : T` | The new value. |

## Notes

- An `ArenaRef` behaves as its value in ordinary expressions, and two handles are
  equal when they point at the same slot.
- There is no public constructor for `ArenaRef`; handles come from `insert`.
- The arena frees everything it holds when it is dropped. The type is there so a
  graph of values, such as closures that refer to each other, can outlive the
  expression that built it without copying.
