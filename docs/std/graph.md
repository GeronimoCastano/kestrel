# std.graph

Undirected graphs and digraphs, with the traversals, shortest paths and components
built on them. The module carries no weights of its own: a weighted search takes
the cost of an edge as a function.

```kestrel
import std.graph

let g : Graph[String] = Graph()
g.addEdge("a", "b")
g.addEdge("a", "c")
g.addEdge("b", "d")
g.addEdge("c", "d")

print(g.nodes())                        // [a, b, c, d]
print(g.neighbors("a"))                 // [b, c]
print(graph.breadthFirst(g, "a"))       // [a, b, c, d]
print(graph.depthFirst(g, "a"))         // [a, b, d, c]
print(graph.shortestPath(g, "a", "d"))  // Some([a, b, d])
print(graph.hasCycle(g))                // true
```

Every result that has to choose an order follows insertion order: nodes come in
the order they were added, and a node's neighbors come in the order their edges
were added. The same calls on the same graph print the same result on every run.

## The Graph type

`Graph[T : Equals + Copy]` is a simple undirected graph. `Graph()` starts empty,
and every change goes through a `mut` method.

| Method | Meaning |
|---|---|
| `addNode(value)` | Adds the node. A node that is already there is left alone. |
| `addEdge(from, to)` | Adds an edge, and adds an endpoint that is missing. A repeated edge changes nothing. |
| `nodes()` | Every node, in the order it was added. |
| `neighbors(of)` | The nodes joined to `of`, in the order those edges were added. |
| `hasNode(value)` | True when the node is in the graph. |
| `nodeCount()` | The number of nodes. |
| `edgeCount()` | The number of edges. A self-loop counts once. |

```kestrel
let g : Graph[Int] = Graph()
g.addEdge(1, 2)        // adds both endpoints
g.addNode(3)
g.addEdge(1, 2)        // already there
print(g.nodes())       // [1, 2, 3]
print(g.nodeCount())   // 3
print(g.edgeCount())   // 1
```

`neighbors` of a node that is not in the graph gives an empty list, so a lookup
never has to go through `hasNode` first.

## The Digraph type

`Digraph[T : Equals + Copy]` holds directed edges. `addEdge(from, to)` gives
`from` a successor; `neighbors` lists successors only. The other methods match
`Graph`.

```kestrel
let d : Digraph[String] = Digraph()
d.addEdge("a", "b")
d.addEdge("b", "c")
print(d.nodes())          // [a, b, c]
print(d.neighbors("b"))   // [c]
print(d.neighbors("c"))   // []
```

## Traversal

Both traversals accept an undirected graph or a digraph and follow its edges.

### `breadthFirst[T : Equals + Copy](g : Graph[T], start : T) : List[T]`

### `breadthFirst[T : Equals + Copy](d : Digraph[T], start : T) : List[T]`

The nodes reachable from `start`, breadth first: `start`, then its neighbors in
insertion order, then their unvisited neighbors, and so on. A node appears once,
at its first visit. An unknown `start` gives an empty list.

| Argument | Meaning |
|---|---|
| `g`, `d` | The graph or digraph to walk. |
| `start : T` | The node the walk begins at. |

```kestrel
let g : Graph[Int] = Graph()
g.addEdge(1, 2)
g.addEdge(1, 3)
g.addEdge(2, 4)
print(graph.breadthFirst(g, 1))   // [1, 2, 3, 4]
print(graph.breadthFirst(g, 9))   // []
```

### `depthFirst[T : Equals + Copy](g : Graph[T], start : T) : List[T]`

### `depthFirst[T : Equals + Copy](d : Digraph[T], start : T) : List[T]`

The nodes reachable from `start` in depth-first preorder: a node comes before
the nodes it reaches, and among a node's neighbors the first added is visited
first. A node appears once, at its first visit. An unknown `start` gives an
empty list.

| Argument | Meaning |
|---|---|
| `g`, `d` | The graph or digraph to walk. |
| `start : T` | The node the walk begins at. |

```kestrel
let g : Graph[Int] = Graph()
g.addEdge(1, 2)
g.addEdge(1, 3)
g.addEdge(2, 4)
print(graph.depthFirst(g, 1))   // [1, 2, 4, 3]
```

## Shortest paths

### `shortestPath[T : Equals + Copy](g : Graph[T], from : T, to : T) : Option[List[T]]`

### `shortestPath[T : Equals + Copy](d : Digraph[T], from : T, to : T) : Option[List[T]]`

A path from `from` to `to` with the fewest edges, as the nodes in order. Breadth
first search finds it, and when several shortest paths exist the walk that
follows insertion order comes back. The result is `None` when either endpoint is
not in the graph, or when `to` cannot be reached at all. A `from` equal to `to`
gives `Some([from])`.

| Argument | Meaning |
|---|---|
| `g`, `d` | The graph or digraph to search. |
| `from : T` | The node the path starts at. |
| `to : T` | The node the path ends at. |

```kestrel
let g : Graph[String] = Graph()
g.addEdge("a", "b")
g.addEdge("b", "c")
print(graph.shortestPath(g, "a", "c"))    // Some([a, b, c])
print(graph.shortestPath(g, "a", "zz"))   // None
```

### `dijkstra[T : Equals + Copy](g : Graph[T], from : T, weight : (T, T) -> double) : Map[T, double]`

### `dijkstra[T : Equals + Copy](d : Digraph[T], from : T, weight : (T, T) -> double) : Map[T, double]`

The length of the shortest path from `from` to every node it can reach, as a map
from node to distance. `from` always maps to `0.0`. A node that cannot be
reached has no entry. An unknown `from` gives an empty map.

`weight(from, to)` must return the cost of one edge, finite and not negative.
When a reachable edge has a negative weight, the result is an empty map. Dijkstra
cannot handle that edge, and a distance built on it would be wrong.

| Argument | Meaning |
|---|---|
| `g`, `d` | The graph or digraph to search. |
| `from : T` | The node every distance is measured from. |
| `weight : (T, T) -> double` | The cost of one edge, given its two endpoints. |

```kestrel
let g : Graph[Int] = Graph()
g.addEdge(1, 2)
g.addEdge(1, 3)
g.addEdge(2, 3)
function cost(a : Int, b : Int) : double =
    if (a == 1 && b == 2) || (a == 2 && b == 1) then 1.0
    else if (a == 1 && b == 3) || (a == 3 && b == 1) then 4.0
    else 2.0

let d := graph.dijkstra(g, 1, cost)
print(d.get(1))   // Some(0.0)
print(d.get(2))   // Some(1.0)
print(d.get(3))   // Some(3.0)
```

## Structure

### `topologicalSort[T : Equals + Copy](d : Digraph[T]) : Option[List[T]]`

A node order in which every edge points forward, or `None` when the digraph has a
cycle. Among the nodes that are ready to come next, the one added first comes
first, so the order is fixed by insertion order.

| Argument | Meaning |
|---|---|
| `d : Digraph[T]` | The digraph to order. |

```kestrel
let d : Digraph[String] = Digraph()
d.addEdge("a", "b")
d.addEdge("a", "c")
d.addEdge("b", "d")
d.addEdge("c", "d")
print(graph.topologicalSort(d))   // Some([a, b, c, d])
```

### `connectedComponents[T : Equals + Copy](g : Graph[T]) : List[List[T]]`

The connected components of an undirected graph. Components come in the order of
their first node, and the nodes inside one come in the order they were added. A
graph with no nodes has no components.

| Argument | Meaning |
|---|---|
| `g : Graph[T]` | The graph to split. |

```kestrel
let g : Graph[Int] = Graph()
g.addEdge(1, 2)
g.addEdge(5, 6)
g.addNode(4)
print(graph.connectedComponents(g))   // [[1, 2], [5, 6], [4]]
```

### `stronglyConnected[T : Equals + Copy](d : Digraph[T]) : List[List[T]]`

The strongly connected components of a digraph: each group is a set of nodes that
all reach each other. Components come in the order of their first node, and the
nodes inside one come in the order they were added. A digraph with no nodes has
no components.

| Argument | Meaning |
|---|---|
| `d : Digraph[T]` | The digraph to split. |

```kestrel
let d : Digraph[Int] = Digraph()
d.addEdge(1, 2)
d.addEdge(2, 3)
d.addEdge(3, 1)
d.addEdge(3, 4)
print(graph.stronglyConnected(d))   // [[1, 2, 3], [4]]
```

### `hasCycle[T : Equals + Copy](g : Graph[T]) : Bool`

### `hasCycle[T : Equals + Copy](d : Digraph[T]) : Bool`

True when the graph has a cycle. In an undirected graph a cycle is a self-loop or
a path that leaves a node and comes back to it; in a digraph it is a directed
cycle, a self-loop included. For a digraph the answer is the same as asking
whether `topologicalSort` gives `None`.

| Argument | Meaning |
|---|---|
| `g`, `d` | The graph or digraph to test. |

```kestrel
let path : Graph[Int] = Graph()
path.addEdge(1, 2)
path.addEdge(2, 3)
print(graph.hasCycle(path))       // false

let loop : Digraph[Int] = Digraph()
loop.addEdge(1, 2)
loop.addEdge(2, 1)
print(graph.hasCycle(loop))       // true
```

## Notes

- A node type needs `Equals` and `Copy`, because the graph stores it as a map key
  and hands copies back from `nodes` and `neighbors`.
- Every graph is a simple graph. Adding an edge that already exists changes
  nothing, so `edgeCount` counts distinct edges and a pair of nodes has one edge.
- Edges are added in call order, and that order decides every tie. Nodes keep
  their insertion order, neighbor lists keep the edge order, and traversal,
  shortest path and topological order all follow it.
- `Graph` and `Digraph` keep no per-edge data. For costs, pass a function to
  `dijkstra` that reads your own table.
