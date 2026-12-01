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
         let directedCyclic : Bool = graph.hasCycle(directed)\n",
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
