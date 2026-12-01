# std.graph

Undirected graphs and digraphs, with the traversals, shortest paths, components,
and heuristic search and planning over a state space. The module carries no
weights of its own: a weighted search takes the cost of an edge as a function.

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

## Search and planning

The search functions do not need a `Graph` or a `Digraph`. They walk a state
space that you describe with functions: `expand` gives a state's successors and
their edge costs, `isGoal` says whether a state is a goal, and `heuristic`
estimates the cost still to go. A state type needs only `Equals` and `Copy`,
because the search stores states in a `MutMap` for the best cost it has seen.
`T` does not have to be `Comparable`: priorities live in a separate
`MinHeap[(double, Int)]`.

### `SearchResult[T]`

```kestrel
public record SearchResult[T](
    path : List[T],
    cost : double,
    expanded : Int,
    frontierPeak : Int,
)
```

The result of a search. `path` runs from the start to the goal, and `cost` is
the sum of the edge costs on it.

| Field | Meaning |
|---|---|
| `path` | The states from the start to a goal, in order. |
| `cost` | The sum of the edge costs along `path`. |
| `expanded` | How many times the search took a state off the frontier and expanded it. A state reopened by a cheaper route counts again. |
| `frontierPeak` | The largest number of frontier entries held at once, counting a state again each time a cheaper route reopened it. |

The statistics are part of the result so two heuristics can be compared on the
same problem. A goal is not expanded, so `expanded` does not count it.

### `aStar[T : Equals + Copy](start : T, isGoal : (T) -> Bool, expand : (T) -> List[(T, double)], heuristic : (T) -> double) : Option[SearchResult[T]]`

A* best-first search. It expands the state with the smallest route cost plus
heuristic, where the route cost is the real cost of the best route found to that
state. When the heuristic never overestimates the remaining cost, the first goal
popped is reached by a cheapest path.

`None` means either that no goal is reachable, or that `expand` returned a
negative edge cost. Dijkstra refuses a negative weight the same way: a negative
edge would make a shortest path wrong, so the result is empty instead of a bad
answer. A start that is already a goal costs no work:
`Some(SearchResult([start], 0.0, 0, 0))`.

```kestrel
import std.graph

function next(a : Int) : List[(Int, double)] {
    if a == 1 { return [(2, 1.0), (3, 5.0)] }
    if a == 2 { return [(4, 1.0)] }
    if a == 3 { return [(4, 1.0)] }
    return []
}
function guess(a : Int) : double = if a == 4 then 0.0 else 1.0

match graph.aStar(1, x => x == 4, next, guess) {
    Some(found) => {
        print(found.path)    // [1, 2, 4]
        print(found.cost)    // 2.0
    },
    None => print("no path"),
}
```

### `weightedAStar[T : Equals + Copy](start : T, isGoal : (T) -> Bool, expand : (T) -> List[(T, double)], heuristic : (T) -> double, weight : double) : Option[SearchResult[T]]`

The same search with the priority `cost so far + weight * heuristic`. A weight
of `1.0` is exactly `aStar`. A weight above `1.0` can expand fewer states and
may return a path whose cost is at most `weight` times the optimal one when the
heuristic is admissible. It gives up the cheapest path for speed. The same
`None` cases as `aStar` apply.

```kestrel
let urgent := graph.weightedAStar(1, x => x == 4, next, guess, 2.0)
```

### `greedyBestFirst[T : Equals + Copy](start : T, isGoal : (T) -> Bool, expand : (T) -> List[(T, double)], heuristic : (T) -> double) : Option[SearchResult[T]]`

Greedy best-first search orders the frontier by `heuristic` alone. It finds a
path when one is reachable, but it makes no optimality claim: the cost in the
result is the real cost of whatever path it found, not necessarily the cheapest
one.

```kestrel
let quick := graph.greedyBestFirst(1, x => x == 4, next, guess)
```

### `PlanTree[T]`

```kestrel
public enum PlanTree[T] {
    Leaf(T),
    Branch(T, List[PlanTree[T]]),
}
```

A plan from an AND/OR search. `Leaf` is a goal that needs no further work.
`Branch` is a state whose action solves every plan in `children`, one for each
member of the chosen AND group. A branch with no children is an action with no
subgoals.

### `andOr[T : Equals + Copy](root : T, isGoal : (T) -> Bool, expand : (T) -> List[List[T]], cost : (T) -> double) : Option[PlanTree[T]]`

AND/OR plan search. The outer list from `expand` is OR: any one of its groups
solves the state. Each inner list is an AND group: every member must be solved
for that alternative to work. `cost` is charged once for every state that is
expanded, and a goal leaf costs nothing.

`andOr` returns the cheapest plan it finds. Alternatives and the members of a
group are tried in list order, and a tie in plan cost goes to the earlier
alternative. A state already on the current path is not entered again, so a
cycle cannot make the search run forever; `None` means no finite plan exists.
A root that is already a goal gives `Some(Leaf(root))`.

```kestrel
function done(s : String) : Bool = s == "clean" || s == "paint"
function steps(s : String) : List[List[String]] {
    if s == "wall" { return [["sand", "prime"], ["clean", "paint"]] }
    return []
}
function price(s : String) : double = 1.0

print(graph.andOr("wall", done, steps, price))
// Some(Branch(wall, [Leaf(clean), Leaf(paint)]))
```

The first group fails because `sand` is neither a goal nor expandable, so the
search moves to the second group and solves both of its members.

### Determinism

All four searches follow the module's insertion-order convention. A frontier
entry carries a sequence number next to its priority, so equal priorities pop in
the order the entries were queued. Alternatives and AND members are tried in
list order. The same input therefore gives the same path, plan and statistics on
every run.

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
- The searches take functions instead of a graph, so they work on any state
  space: a grid, a puzzle, a game position. The heuristic is the only part that
  knows the domain.
- `aStar` promises a cheapest path only when the heuristic is admissible: it
  never overestimates the cost to a goal and is zero on a goal. `weightedAStar`
  and `greedyBestFirst` make weaker or no such promise.
