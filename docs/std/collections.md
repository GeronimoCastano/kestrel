# std.collections

The names of the standard containers, in one import.

```kestrel
import std.collections

let names := List()            // an immutable list
let mut counts := MutMap()     // a map you can change
counts.put("a", 1)
print(names.length())
print(counts.get("a"))
```

The types live in the prelude and are available without an import; this module
exists so a file can say what it uses in one line, and so a reader sees the
container names together.

## The containers

| Name | Shape | Changes? | Order of its items |
|---|---|---|---|
| `List[T]` | A sequence with cheap prepend and structural sharing. | No | By position |
| `Array[T]` | A contiguous sequence with indexing and in-place update. | Yes | By position |
| `Map[K, V]` | A persistent map from keys to values. | No | Not specified |
| `MutMap[K, V]` | A map with `put`, `remove` and `clear`. | Yes | Not specified |
| `Set[T]` | A persistent set of distinct values. | No | Not specified |
| `MutSet[T]` | A set with `add`, `remove` and `clear`. | Yes | Not specified |
| `SortedSet[T]` | A set that keeps its values in order. | No | Sorted |

## Notes

- A container is a value. `List` and `Map` are persistent: a change returns a new
  value and the old one stays valid. `Array` and the `Mut*` types change in place.
- `map.sorted()` and `set.sorted()` give the entries in order.
- The methods are documented under [`std.core`](core.md): `List.take`,
  `Map.merge`, `Set.union`, `Array.insert` and the rest.
- `Map` keys and `Set` values need `Equals`; a sorted container also needs an
  order.
