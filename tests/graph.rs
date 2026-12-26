//! std.graph: undirected graphs and digraphs, their traversals, shortest paths and
//! components.
use kestrel::modules::check_source;
use std::process::{Command, Output};

fn run(source: &str) -> Output {
    let dir = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("main.kes");
    std::fs::write(&file, source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .current_dir(dir.path())
        .output()
        .unwrap()
}

fn stdout(source: &str) -> String {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn good(source: &str) {
    let checked = check_source("graph.kes", source);
    assert!(
        checked.checked.is_ok(),
        "{source}\n{:#?}",
        checked.checked.diagnostics
    );
}

#[test]
fn the_module_exposes_the_documented_surface() {
    good(
        "import std.graph\n\
         let undirected : Graph[Int] = Graph()\n\
         undirected.addNode(1)\n\
         undirected.addEdge(1, 2)\n\
         let nodes : List[Int] = undirected.nodes()\n\
         let near : List[Int] = undirected.neighbors(1)\n\
         let there : Bool = undirected.hasNode(1)\n\
         let size : Int = undirected.nodeCount()\n\
         let edges : Int = undirected.edgeCount()\n\
         let directed : Digraph[String] = Digraph()\n\
         directed.addNode(\"a\")\n\
         directed.addEdge(\"a\", \"b\")\n\
         let successors : List[String] = directed.neighbors(\"a\")\n\
         let bfs : List[Int] = graph.breadthFirst(undirected, 1)\n\
         let directedBfs : List[String] = graph.breadthFirst(directed, \"a\")\n\
         let dfs : List[Int] = graph.depthFirst(undirected, 1)\n\
         let directedDfs : List[String] = graph.depthFirst(directed, \"a\")\n\
         let path : Option[List[Int]] = graph.shortestPath(undirected, 1, 2)\n\
         let directedPath : Option[List[String]] = graph.shortestPath(directed, \"a\", \"b\")\n\
         let distances : Map[Int, double] = graph.dijkstra(undirected, 1, (a, b) => 1.0)\n\
         let directedDistances : Map[String, double] = graph.dijkstra(directed, \"a\", (a, b) => 1.0)\n\
         let order : Option[List[String]] = graph.topologicalSort(directed)\n\
         let components : List[List[Int]] = graph.connectedComponents(undirected)\n\
         let groups : List[List[String]] = graph.stronglyConnected(directed)\n\
         let cyclic : Bool = graph.hasCycle(undirected)\n\
         let directedCyclic : Bool = graph.hasCycle(directed)\n\
         let search : Option[SearchResult[Int]] = graph.aStar(1, x => x == 1, x => [(2, 1.0)], x => 0.0)\n\
         let weighted : Option[SearchResult[Int]] = graph.weightedAStar(1, x => x == 1, x => [(2, 1.0)], x => 0.0, 2.0)\n\
         let greedy : Option[SearchResult[Int]] = graph.greedyBestFirst(1, x => x == 1, x => [(2, 1.0)], x => 0.0)\n\
         let plan : Option[PlanTree[Int]] = graph.andOr(1, x => x == 1, x => [[2]], x => 0.0)\n\
         let result : SearchResult[Int] = SearchResult([1], 0.0, 0, 0)\n\
         let foundPath : List[Int] = result.path\n\
         let foundCost : double = result.cost\n\
         let foundExpanded : Int = result.expanded\n\
         let peak : Int = result.frontierPeak\n\
         let tree : PlanTree[Int] = Branch(1, [Leaf(2)])\n",
    );
}

#[test]
fn nodes_edges_and_membership_follow_insertion_order() {
    let output = stdout(
        "import std.graph\n\
         let g : Graph[String] = Graph()\n\
         g.addNode(\"a\")\n\
         g.addEdge(\"a\", \"b\")\n\
         g.addEdge(\"c\", \"a\")\n\
         print(g.nodes())\n\
         print(g.neighbors(\"a\"))\n\
         print(g.neighbors(\"b\"))\n\
         print(g.hasNode(\"c\"))\n\
         print(g.hasNode(\"zz\"))\n\
         print(g.nodeCount())\n\
         print(g.edgeCount())\n\
         g.addEdge(\"a\", \"b\")\n\
         g.addNode(\"a\")\n\
         print(g.edgeCount())\n\
         print(g.nodeCount())\n\
         print(g.neighbors(\"zz\"))\n",
    );
    assert_eq!(
        output,
        "[a, b, c]\n[b, c]\n[a]\ntrue\nfalse\n3\n2\n2\n3\n[]\n"
    );
}

#[test]
fn traversals_follow_neighbor_order() {
    let output = stdout(
        "import std.graph\n\
         let g : Graph[Int] = Graph()\n\
         g.addEdge(1, 2)\n\
         g.addEdge(1, 3)\n\
         g.addEdge(2, 4)\n\
         g.addEdge(3, 4)\n\
         print(graph.breadthFirst(g, 1))\n\
         print(graph.depthFirst(g, 1))\n\
         print(graph.breadthFirst(g, 9))\n\
         print(graph.depthFirst(g, 9))\n\
         let d : Digraph[Int] = Digraph()\n\
         d.addEdge(1, 2)\n\
         d.addEdge(1, 3)\n\
         d.addEdge(2, 4)\n\
         d.addEdge(3, 4)\n\
         print(graph.breadthFirst(d, 1))\n\
         print(graph.depthFirst(d, 1))\n",
    );
    assert_eq!(
        output,
        "[1, 2, 3, 4]\n[1, 2, 4, 3]\n[]\n[]\n[1, 2, 3, 4]\n[1, 2, 4, 3]\n"
    );
}

#[test]
fn shortest_paths_are_none_for_unknown_or_unreachable_endpoints() {
    let output = stdout(
        "import std.graph\n\
         let g : Graph[String] = Graph()\n\
         g.addEdge(\"a\", \"b\")\n\
         g.addEdge(\"b\", \"c\")\n\
         g.addEdge(\"a\", \"d\")\n\
         g.addEdge(\"d\", \"c\")\n\
         print(graph.shortestPath(g, \"a\", \"c\"))\n\
         print(graph.shortestPath(g, \"c\", \"a\"))\n\
         print(graph.shortestPath(g, \"a\", \"a\"))\n\
         print(graph.shortestPath(g, \"a\", \"zz\"))\n\
         print(graph.shortestPath(g, \"zz\", \"a\"))\n\
         g.addNode(\"island\")\n\
         print(graph.shortestPath(g, \"a\", \"island\"))\n\
         let d : Digraph[String] = Digraph()\n\
         d.addEdge(\"a\", \"b\")\n\
         d.addEdge(\"b\", \"c\")\n\
         d.addEdge(\"a\", \"c\")\n\
         print(graph.shortestPath(d, \"a\", \"c\"))\n\
         print(graph.shortestPath(d, \"c\", \"a\"))\n",
    );
    assert_eq!(
        output,
        "Some([a, b, c])\nSome([c, b, a])\nSome([a])\nNone\nNone\nNone\nSome([a, c])\nNone\n"
    );
}

#[test]
fn dijkstra_matches_hand_computed_distances() {
    let output = stdout(
        "import std.graph\n\
         let g : Graph[Int] = Graph()\n\
         g.addEdge(1, 2)\n\
         g.addEdge(1, 3)\n\
         g.addEdge(2, 3)\n\
         g.addEdge(2, 4)\n\
         g.addEdge(3, 4)\n\
         g.addNode(5)\n\
         function cost(a : Int, b : Int) : double {\n\
             if (a == 1 && b == 2) || (a == 2 && b == 1) { return 1.0 }\n\
             if (a == 1 && b == 3) || (a == 3 && b == 1) { return 4.0 }\n\
             if (a == 2 && b == 3) || (a == 3 && b == 2) { return 2.0 }\n\
             if (a == 2 && b == 4) || (a == 4 && b == 2) { return 6.0 }\n\
             if (a == 3 && b == 4) || (a == 4 && b == 3) { return 1.0 }\n\
             return 0.0\n\
         }\n\
         let found := graph.dijkstra(g, 1, cost)\n\
         print(found.get(1))\n\
         print(found.get(2))\n\
         print(found.get(3))\n\
         print(found.get(4))\n\
         print(found.get(5))\n\
         print(found.length())\n\
         print(graph.dijkstra(g, 99, cost).length())\n\
         let negative : Digraph[Int] = Digraph()\n\
         negative.addEdge(1, 2)\n\
         negative.addEdge(2, 3)\n\
         print(graph.dijkstra(negative, 1, (a, b) => if b == 3 then -2.0 else 1.0).length())\n",
    );
    assert_eq!(
        output,
        "Some(0.0)\nSome(1.0)\nSome(3.0)\nSome(4.0)\nNone\n4\n0\n0\n"
    );
}

#[test]
fn topological_sort_orders_a_dag_and_refuses_a_cycle() {
    let output = stdout(
        "import std.graph\n\
         let dag : Digraph[String] = Digraph()\n\
         dag.addEdge(\"a\", \"b\")\n\
         dag.addEdge(\"a\", \"c\")\n\
         dag.addEdge(\"b\", \"d\")\n\
         dag.addEdge(\"c\", \"d\")\n\
         print(graph.topologicalSort(dag))\n\
         print(graph.hasCycle(dag))\n\
         let cycle : Digraph[String] = Digraph()\n\
         cycle.addEdge(\"a\", \"b\")\n\
         cycle.addEdge(\"b\", \"c\")\n\
         cycle.addEdge(\"c\", \"a\")\n\
         print(graph.topologicalSort(cycle))\n\
         print(graph.hasCycle(cycle))\n\
         let loop : Digraph[Int] = Digraph()\n\
         loop.addEdge(1, 1)\n\
         print(graph.topologicalSort(loop))\n\
         print(graph.hasCycle(loop))\n",
    );
    assert_eq!(
        output,
        "Some([a, b, c, d])\nfalse\nNone\ntrue\nNone\ntrue\n"
    );
}

#[test]
fn undirected_cycles_include_paths_that_return_and_self_loops() {
    let output = stdout(
        "import std.graph\n\
         let path : Graph[Int] = Graph()\n\
         path.addEdge(1, 2)\n\
         path.addEdge(2, 3)\n\
         print(graph.hasCycle(path))\n\
         let triangle : Graph[Int] = Graph()\n\
         triangle.addEdge(1, 2)\n\
         triangle.addEdge(2, 3)\n\
         triangle.addEdge(3, 1)\n\
         print(graph.hasCycle(triangle))\n\
         let selfish : Graph[Int] = Graph()\n\
         selfish.addEdge(7, 7)\n\
         print(graph.hasCycle(selfish))\n\
         let empty : Graph[Int] = Graph()\n\
         print(graph.hasCycle(empty))\n",
    );
    assert_eq!(output, "false\ntrue\ntrue\nfalse\n");
}

#[test]
fn components_come_in_the_order_their_first_node_was_added() {
    let output = stdout(
        "import std.graph\n\
         let g : Graph[Int] = Graph()\n\
         g.addEdge(1, 2)\n\
         g.addEdge(2, 3)\n\
         g.addEdge(5, 6)\n\
         g.addNode(4)\n\
         print(graph.connectedComponents(g))\n\
         let d : Digraph[Int] = Digraph()\n\
         d.addEdge(1, 2)\n\
         d.addEdge(2, 3)\n\
         d.addEdge(3, 1)\n\
         d.addEdge(3, 4)\n\
         d.addEdge(4, 5)\n\
         d.addEdge(5, 4)\n\
         print(graph.stronglyConnected(d))\n",
    );
    assert_eq!(output, "[[1, 2, 3], [5, 6], [4]]\n[[1, 2, 3], [4, 5]]\n");
}

#[test]
fn a_star_finds_the_known_optimal_grid_path() {
    let output = stdout(
        r#"import std.graph
let start := (0, 0)
let goal := (3, 3)
function blocked(p : (Int, Int)) : Bool = p == (0, 2) || p == (1, 2) || p == (2, 2)
function isGoal(p : (Int, Int)) : Bool = p == goal
function next(p : (Int, Int)) : List[((Int, Int), double)] {
    let (row, col) := p
    let steps := [(1, 0), (-1, 0), (0, 1), (0, -1)]
    let out : Array[((Int, Int), double)] = Array.empty()
    for (step in steps) {
        let beside := (row + step[0], col + step[1])
        if beside[0] >= 0 && beside[0] < 4 && beside[1] >= 0 && beside[1] < 4 && !blocked(beside) {
            out.append((beside, 1.0))
        }
    }
    return out.toList()
}
function manhattan(p : (Int, Int)) : double {
    let (row, col) := p
    return ((row - goal[0]).abs() + (col - goal[1]).abs()).toDouble()
}
match graph.aStar(start, isGoal, next, manhattan) {
    Some(found) => {
        print(found.cost)
        print(found.path.length())
        print(found.path.first())
        print(found.path.last())
        print(found.expanded > 0)
        print(found.frontierPeak > 0)
    },
    None => print("no path"),
}
"#,
    );
    assert_eq!(output, "6.0\n7\nSome((0, 0))\nSome((3, 3))\ntrue\ntrue\n");
}

#[test]
fn a_star_matches_dijkstra_on_a_weighted_graph() {
    let output = stdout(
        r#"import std.graph
let g : Graph[Int] = Graph()
g.addEdge(1, 2)
g.addEdge(1, 3)
g.addEdge(2, 3)
g.addEdge(2, 4)
g.addEdge(3, 4)
function cost(a : Int, b : Int) : double {
    if (a == 1 && b == 2) || (a == 2 && b == 1) { return 1.0 }
    if (a == 1 && b == 3) || (a == 3 && b == 1) { return 4.0 }
    if (a == 2 && b == 3) || (a == 3 && b == 2) { return 2.0 }
    if (a == 2 && b == 4) || (a == 4 && b == 2) { return 6.0 }
    if (a == 3 && b == 4) || (a == 4 && b == 3) { return 1.0 }
    return 0.0
}
function successors(g : Graph[Int], a : Int) : List[(Int, double)] {
    let out : Array[(Int, double)] = Array.empty()
    for (b in g.neighbors(a)) {
        out.append((b, cost(a, b)))
    }
    return out.toList()
}
let next := (a : Int) => successors(g, a)
let zero := (a : Int) => 0.0
let distances := graph.dijkstra(g, 1, cost)
match graph.aStar(1, x => x == 4, next, zero) {
    Some(found) => {
        print(found.cost)
        print(distances.get(4))
    },
    None => print("none"),
}
"#,
    );
    assert_eq!(output, "4.0\nSome(4.0)\n");
}

#[test]
fn weighted_a_star_lands_between_greedy_and_optimal() {
    let output = stdout(
        r#"import std.graph
function nextStep(a : Int) : List[(Int, double)] {
    if a == 1 { return [(2, 1.0), (3, 1.0), (4, 2.0)] }
    if a == 2 { return [(5, 4.0)] }
    if a == 3 { return [(5, 6.0)] }
    if a == 4 { return [(5, 10.0)] }
    return []
}
function guess(a : Int) : double {
    if a == 1 { return 5.0 }
    if a == 2 { return 4.0 }
    if a == 3 { return 1.0 }
    if a == 4 { return 0.0 }
    return 0.0
}
function costOf(found : Option[SearchResult[Int]]) : double = match found {
    Some(result) => result.cost,
    None => -1.0,
}
let isGoal := (a : Int) => a == 5
print(costOf(graph.aStar(1, isGoal, nextStep, guess)))
print(costOf(graph.weightedAStar(1, isGoal, nextStep, guess, 2.0)))
print(costOf(graph.greedyBestFirst(1, isGoal, nextStep, guess)))
print(costOf(graph.weightedAStar(1, isGoal, nextStep, guess, 1.0)) == costOf(graph.aStar(1, isGoal, nextStep, guess)))
print(costOf(graph.weightedAStar(1, isGoal, nextStep, guess, 2.0)) >= costOf(graph.aStar(1, isGoal, nextStep, guess)))
print(costOf(graph.weightedAStar(1, isGoal, nextStep, guess, 2.0)) <= costOf(graph.greedyBestFirst(1, isGoal, nextStep, guess)))
"#,
    );
    assert_eq!(output, "5.0\n7.0\n12.0\ntrue\ntrue\ntrue\n");
}

#[test]
fn a_start_that_is_already_a_goal_reports_no_work() {
    let output = stdout(
        r#"import std.graph
function explode(a : Int) : List[(Int, double)] = [(2, -5.0)]
function estimate(a : Int) : double = 1.0
match graph.aStar(7, x => x == 7, explode, estimate) {
    Some(found) => {
        print(found.path)
        print(found.cost)
        print(found.expanded)
        print(found.frontierPeak)
    },
    None => print("none"),
}
"#,
    );
    assert_eq!(output, "[7]\n0.0\n0\n0\n");
}

#[test]
fn an_unreachable_goal_gives_none() {
    let output = stdout(
        r#"import std.graph
function nextStep(a : Int) : List[(Int, double)] = if a == 1 then [(2, 1.0)] else []
match graph.aStar(1, x => x == 3, nextStep, x => 0.0) {
    Some(_) => print("found"),
    None => print("none"),
}
"#,
    );
    assert_eq!(output, "none\n");
}

#[test]
fn a_negative_edge_cost_is_refused() {
    let output = stdout(
        r#"import std.graph
function nextStep(a : Int) : List[(Int, double)] = if a == 1 then [(2, -1.0)] else [(3, 1.0)]
let isGoal := (a : Int) => a == 3
let zero := (a : Int) => 0.0
print(graph.aStar(1, isGoal, nextStep, zero).isNone())
print(graph.weightedAStar(1, isGoal, nextStep, zero, 2.0).isNone())
print(graph.greedyBestFirst(1, isGoal, nextStep, zero).isNone())
"#,
    );
    assert_eq!(output, "true\ntrue\ntrue\n");
}

#[test]
fn and_or_solves_every_member_of_an_and_group() {
    let output = stdout(
        r#"import std.graph
function isGoal(s : String) : Bool = s == "left" || s == "right"
function next(s : String) : List[List[String]] {
    if s == "root" { return [["missing", "left"], ["left", "right"]] }
    return []
}
function cost(s : String) : double = 1.0
print(graph.andOr("root", isGoal, next, cost))
"#,
    );
    assert_eq!(output, "Some(Branch(root, [Leaf(left), Leaf(right)]))\n");
}

#[test]
fn and_or_returns_the_cheapest_plan_and_cuts_cycles() {
    let output = stdout(
        r#"import std.graph
function isGoal(s : String) : Bool = s == "ga" || s == "gb"
function next(s : String) : List[List[String]] {
    if s == "root" { return [["root"], ["a"], ["b"]] }
    if s == "a" { return [["ga"]] }
    if s == "b" { return [["gb"]] }
    return []
}
function cost(s : String) : double {
    if s == "a" { return 10.0 }
    if s == "b" { return 1.0 }
    return 0.0
}
print(graph.andOr("root", isGoal, next, cost))
"#,
    );
    assert_eq!(output, "Some(Branch(root, [Branch(b, [Leaf(gb)])]))\n");
}

#[test]
fn search_is_deterministic_for_the_same_input() {
    let output = stdout(
        r#"import std.graph
function nextStep(a : Int) : List[(Int, double)] {
    if a == 1 { return [(2, 1.0), (3, 1.0)] }
    if a == 2 { return [(4, 1.0)] }
    if a == 3 { return [(5, 1.0)] }
    return []
}
function guess(a : Int) : double = if a == 5 then 0.0 else 0.5
let isGoal := (a : Int) => a == 4 || a == 5
print(graph.aStar(1, isGoal, nextStep, guess))
print(graph.aStar(1, isGoal, nextStep, guess))
print(graph.greedyBestFirst(1, isGoal, nextStep, guess))
print(graph.greedyBestFirst(1, isGoal, nextStep, guess))
"#,
    );
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(lines.len(), 4, "{output}");
    assert_eq!(lines[0], lines[1]);
    assert_eq!(lines[2], lines[3]);
}

#[test]
fn a_star_reopens_a_state_reached_first_by_a_pricier_route() {
    let output = stdout(
        r#"import std.graph
function next(a : Int) : List[(Int, double)] {
    if a == 1 { return [(2, 1.0), (3, 2.0)] }
    if a == 2 { return [(5, 4.0)] }
    if a == 3 { return [(5, 0.0)] }
    return []
}
// The estimate at the start is inconsistent with the edge to 2, but it never
// overestimates, so the cheap route through 3 has to reopen 5 when it arrives.
function guess(a : Int) : double = if a == 1 then 2.0 else 0.0
match graph.aStar(1, x => x == 5, next, guess) {
    Some(found) => {
        print(found.cost)
        print(found.expanded)
    },
    None => print("none"),
}
"#,
    );
    assert_eq!(output, "2.0\n3\n");
}

/// Each walk keeps its own stack, so a path of 100,000 nodes does not end the program.
#[test]
fn long_paths_and_large_hubs_stay_within_the_stack() {
    let output = stdout(
        r#"import std.graph.{Digraph, Graph, breadthFirst, connectedComponents, depthFirst, stronglyConnected, topologicalSort}
let n := 100000
let ring : Digraph[Int] := Digraph()
let line : Digraph[Int] := Digraph()
let path : Graph[Int] := Graph()
for (i in 0..n) {
    ring.addEdge(i, (i + 1) % n)
    line.addEdge(i, i + 1)
    path.addEdge(i, i + 1)
}
let whole := stronglyConnected(ring)
print(whole.length(), whole[0].length(), whole[0][0], whole[0][n - 1])
print(stronglyConnected(line).length(), connectedComponents(path).length())
print(depthFirst(path, 0).length(), breadthFirst(path, 0).length())
print((topologicalSort(line) ?? []).length())
let hub : Graph[Int] := Graph()
for (i in 1..=2000) { hub.addEdge(0, i) }
hub.addEdge(0, 5)
print(hub.neighbors(0).length(), hub.neighbors(0)[1999], hub.neighbors(7), hub.edgeCount())
"#,
    );
    assert_eq!(
        output,
        "1 100000 0 99999\n100001 1\n100001 100001\n100001\n2000 2000 [0] 2000\n"
    );
}
