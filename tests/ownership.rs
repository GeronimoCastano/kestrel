use kestrel::{
    checker::{Checked, check},
    parse_file,
};

const COUNTER: &str = include_str!("../testdata/language/mutation.kes");
const OWN: &str =
    "function own(move c : Counter) : void {}\nfunction read(c : Counter) : Int = c.current()\n";
const SHAPES: &str = "class Square {\npublic final side : double\nnew(side : double) { this.side = side }\npublic function area() : double = this.side * this.side\n}\nclass Panel {\npublic final square : &Square\nnew(square : Square) { this.square = square }\npublic function area() : double = this.square.area()\n}\nfunction consume(move s : Square) : void {}\n";

fn checked(source: &str) -> Checked {
    check(&parse_file("ownership.kes", source))
}
fn good(source: &str) {
    let result = checked(source);
    assert!(result.is_ok(), "{source}\n{:#?}", result.diagnostics);
}
fn refuses(source: &str, code: &str) {
    let result = checked(source);
    assert!(
        result.diagnostics.iter().any(|d| d.code == code),
        "Expected {code}: {source}\n{:#?}",
        result.diagnostics
    );
}
fn counter(code: &str) -> String {
    format!("{COUNTER}{OWN}{code}")
}
fn shapes(code: &str) -> String {
    format!("{SHAPES}{code}")
}

#[test]
fn binding_or_passing_to_move_hands_a_class_value_over() {
    refuses(
        &counter("let a := Counter()\nlet b := a\na.current()"),
        "E_USE_AFTER_MOVE",
    );
    refuses(
        &counter("let c := Counter()\nown(c)\nc.current()"),
        "E_USE_AFTER_MOVE",
    );
    refuses(
        &counter("let c := Counter()\nc |> own\nread(c)"),
        "E_USE_AFTER_MOVE",
    );
    refuses(
        &counter("let c := Counter()\nown(c)\nown(c)"),
        "E_USE_AFTER_MOVE",
    );
    good(&counter("let c := Counter()\nread(c)\nread(c)\nown(c)"));
    good(&counter("let a := Counter()\nlet b := a\nb.current()"));
}

#[test]
fn arrow_move_inputs_consume_the_argument_and_refuse_a_borrowed_payload() {
    good(
        "class Payload {public final label : String\nnew(label : String) {this.label=label}}\nalias Consume = (move value : Payload) -> String\nfunction take(move p : Payload) : String=p.label\nlet f : Consume=(move actual : Payload) => take(actual)\nf(value=Payload(\"owned\"))",
    );
    let header = "class Payload {public final label : String\nnew(label : String) {this.label=label}}\nalias Consume = (move value : Payload) -> String\n";
    good(&format!(
        "{header}function good(f : Consume,move p : Payload) : String=f(value=p)"
    ));
    refuses(
        &format!("{header}function bad(f : Consume,p : Payload) : String=f(value=p)"),
        "E_MOVE_BORROWED",
    );
    refuses(
        &format!(
            "{header}function bad(f : Consume) : String {{let p:=Payload(\"heap\"+\" value\")\nf(value=p)\np.label}}"
        ),
        "E_USE_AFTER_MOVE",
    );
}

#[test]
fn written_mutable_callback_types_move_without_hiding_borrowed_captures() {
    let header = "alias Counter = mut (() -> Int)\nfunction make() : Counter {let mut n:=0\nmove () => {n=n+1\nn}}\nfunction take(move f : Counter) : Int=f()\n";
    good(&format!(
        "{header}let f:=make()\nlet g:=f\ng()\ng()\ntake(g)"
    ));
    refuses(
        &format!("{header}let f:=make()\nlet g:=f\nf()"),
        "E_USE_AFTER_MOVE",
    );
    refuses(
        &format!("{header}let f:=make()\ntake(f)\nf()"),
        "E_USE_AFTER_MOVE",
    );
    refuses(
        "function bad() : mut (() -> Int) {let mut n:=0\n() => {n=n+1\nn}}",
        "E_LAMBDA_ESCAPE",
    );
    refuses(
        "function take(move f : mut (() -> Int)) : Int=f()\nfunction bad() : Int {let mut n:=0\ntake(() => {n=n+1\nn})}",
        "E_LAMBDA_ESCAPE",
    );
}

#[test]
fn borrowed_parameters_cannot_be_handed_over() {
    refuses(
        &counter("function pass(c : Counter) : void = own(c)"),
        "E_MOVE_BORROWED",
    );
    refuses(
        &counter("function pass(mut c : Counter) : void = own(c)"),
        "E_MOVE_BORROWED",
    );
    good(&counter("function pass(move c : Counter) : void = own(c)"));
    refuses(
        &counter("class Holder { var c : Counter\nnew(c : Counter) { this.c = c } }"),
        "E_MOVE_BORROWED",
    );
    good(&counter(
        "class Holder { var c : Counter\nnew(move c : Counter) { this.c = c } }",
    ));
    refuses(
        &counter("enum Slot { Full(Counter)\nEmpty }\nfunction wrap(c : Counter) : Slot = Full(c)"),
        "E_MOVE_BORROWED",
    );
    refuses(
        &counter("function wrap(c : Counter) : List[Counter] = [c]"),
        "E_MOVE_BORROWED",
    );
}

#[test]
fn strings_and_persistent_collections_copy_like_int() {
    good(
        "let key := \"score\"\nlet m := Map(key => 10)\nlet value : Option[Int] = m.get(key)\nlet again := key",
    );
    good(
        "enum ParseError extends Error { Parse(String) }\nfunction parse(s : String) : Int or ParseError { if s == \"\" { return Parse(s) }\n42 }\nlet text := \"\"\nlet n := parse(text)\nlet same := text",
    );
    good("class Name { final value : String\nnew(value : String) { this.value = value } }");
    good(
        "let xs := Set(1, 2)\nlet ys := xs\nlet zs := xs.add(3)\nlet list := [\"a\"]\nlet same := [list, list]",
    );
    good(
        "function first(m : Map[String, String]) : String = match m.get(\"a\") { Some(v) => v, None => \"\", }",
    );
}

#[test]
fn branches_and_reassignment_change_what_is_moved() {
    refuses(
        &counter(
            "function f(flag : Bool) : Int { let c := Counter()\nif flag { own(c) }\nc.current() }",
        ),
        "E_USE_AFTER_MOVE",
    );
    good(&counter(
        "function f(flag : Bool) : Int { let c := Counter()\nif flag { own(c)\nreturn 0 }\nc.current() }",
    ));
    good(&counter(
        "function f(flag : Bool) : void { let c := Counter()\nif flag { own(c) } else { own(c) } }",
    ));
    good(&counter(
        "function f() : Int { let mut c := Counter()\nown(c)\nc = Counter()\nc.current() }",
    ));
    refuses(
        &counter(
            "function f(flag : Bool) : Int { let c := Counter()\nlet n := match flag { true => { own(c)\n1 }, false => 0, }\nc.current() }",
        ),
        "E_USE_AFTER_MOVE",
    );
}

#[test]
fn loops_cannot_hand_over_the_same_value_twice() {
    refuses(
        &counter("function f() : void { let c := Counter()\nfor (x in [1, 2]) { own(c) } }"),
        "E_USE_AFTER_MOVE",
    );
    refuses(
        &counter("function f(go : Bool) : void { let c := Counter()\nwhile go { own(c) } }"),
        "E_USE_AFTER_MOVE",
    );
    good(&counter(
        "function f() : void { let mut c := Counter()\nfor (x in [1, 2]) { own(c)\nc = Counter() } }",
    ));
    good(&counter(
        "function f() : void { let c := Counter()\nfor (x in [1, 2]) { own(c)\nbreak } }",
    ));
    good(&counter(
        "function f() : void { for (x in [1, 2]) { let c := Counter()\nown(c) } }",
    ));
}

#[test]
fn fields_and_pattern_parts_move_only_when_handed_over() {
    let pair = "class Pair { public var left : Counter\npublic var right : Counter\nnew() { this.left = Counter()\nthis.right = Counter() } }\n";
    good(&counter(&format!(
        "{pair}let pair := Pair()\nlet l := pair.left\nread(l)\nread(pair.left)"
    )));
    refuses(
        &counter(&format!(
            "{pair}let pair := Pair()\nlet l := pair.left\nown(l)\nread(pair.left)"
        )),
        "E_USE_AFTER_MOVE",
    );
    good(&counter(&format!(
        "{pair}let pair := Pair()\nlet l := pair.left\nown(l)\nread(pair.right)"
    )));
    refuses(
        &counter(
            "enum Slot { Full(Counter)\nEmpty }\nfunction f() : Int { let slot := Full(Counter())\nmatch slot { Full(c) => own(c), Empty => {}, }\nmatch slot { Full(c) => c.current(), Empty => 0, } }",
        ),
        "E_USE_AFTER_MOVE",
    );
    refuses(
        &counter("function f(xs : List[Counter]) : void { for (c in xs) { own(c) } }"),
        "E_MOVE_BORROWED",
    );
}

#[test]
fn panel_borrows_a_square_that_outlives_it() {
    good(include_str!("../testdata/language/panel.kes"));
    good(&shapes(
        "function total(s : Square) : double { let p := Panel(s)\np.area() }",
    ));
    good(&shapes("let p := Panel(Square(2.0))\np.area()"));
    refuses(
        &shapes("let sq := Square(2.0)\nlet p := Panel(sq)\nconsume(sq)\np.area()"),
        "E_BORROW_CONFLICT",
    );
    good(&shapes(
        "let sq := Square(2.0)\nlet p := Panel(sq)\np.area()\nconsume(sq)",
    ));
    refuses(
        &shapes("function make() : Panel { let sq := Square(2.0)\nPanel(sq) }"),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &shapes("function make() : Panel = Panel(Square(2.0))"),
        "E_BORROW_TEMPORARY",
    );
    good(&shapes("function make(s : Square) : Panel = Panel(s)"));
}

#[test]
fn stored_borrows_must_come_from_the_constructor_caller() {
    refuses(
        &shapes(
            "class Frame { public var square : &Square\nnew(s : Square) { this.square = s }\npublic mut function attach(s : Square) : void { this.square = s } }",
        ),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &shapes(
            "class Frame { public final square : &Square\nnew() { let s := Square(1.0)\nthis.square = s } }",
        ),
        "E_BORROW_ESCAPE",
    );
}

#[test]
fn returned_borrows_stay_tied_to_their_arguments() {
    let biggest = "function biggest(a : Square, b : Square) : Square = if a.area() > b.area() then a else b\n";
    good(&shapes(&format!(
        "{biggest}let s := Square(1.0)\nlet t := Square(2.0)\nlet big := biggest(s, t)\nbig.area()"
    )));
    refuses(
        &shapes(&format!(
            "{biggest}let s := Square(1.0)\nlet t := Square(2.0)\nlet big := biggest(s, t)\nconsume(s)\nbig.area()"
        )),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &shapes(&format!(
            "{biggest}function make() : Square {{ let s := Square(1.0)\nlet t := Square(2.0)\nbiggest(s, t) }}"
        )),
        "E_BORROW_ESCAPE",
    );
    good(&shapes(&format!(
        "{biggest}function pick(a : Square, b : Square) : Square = biggest(b, a)"
    )));
    good(&shapes(
        "function make() : Square { let s := Square(1.0)\ns }",
    ));
    good(&shapes("function side(s : Square) : double = s.side"));
}

fn borrowing_chain(length: usize, reverse: bool) -> String {
    let mut functions = vec!["function id0(s : Square) : Square = s\n".to_owned()];
    functions.extend(
        (1..length).map(|i| format!("function id{i}(s : Square) : Square = id{}(s)\n", i - 1)),
    );
    if reverse {
        functions.reverse();
    }
    functions.concat()
}

#[test]
fn long_call_chains_reach_complete_borrow_summaries_in_both_source_orders() {
    for reverse in [false, true] {
        let chain = borrowing_chain(24, reverse);
        good(&shapes(&format!(
            "{chain}let s := Square(1.0)\nlet view := id23(s)\nview.area()"
        )));
        refuses(
            &shapes(&format!(
                "{chain}function bad() : Square {{let s := Square(1.0)\nid23(s)}}"
            )),
            "E_BORROW_ESCAPE",
        );
        refuses(
            &shapes(&format!(
                "{chain}let s := Square(1.0)\nlet view := id23(s)\nconsume(s)\nview.area()"
            )),
            "E_BORROW_CONFLICT",
        );
    }
}

#[test]
fn unfinished_borrow_analysis_fails_instead_of_exporting_partial_facts() {
    refuses(&shapes(&borrowing_chain(300, true)), "E_BORROW_LIMIT");
}

#[test]
fn deeply_nested_loops_cannot_move_the_same_value_again() {
    let mut outer = "function nested() : void {\n".to_owned();
    for i in 0..4 {
        outer.push_str(&format!(
            "for (let i{i} : Int = 0; i{i} < 2; i{i} = i{i} + 1) {{\n"
        ));
    }
    refuses(
        &shapes(&format!(
            "{outer}let s := Square(1.0)\nfor (let j : Int = 0; j < 2; j = j + 1) {{consume(s)}}\n{}",
            "}\n".repeat(5)
        )),
        "E_USE_AFTER_MOVE",
    );
    good(&shapes(&format!(
        "{outer}for (let j : Int = 0; j < 2; j = j + 1) {{let s := Square(1.0)\nconsume(s)}}\n{}",
        "}\n".repeat(5)
    )));
}

#[test]
fn loop_carried_borrows_reach_all_possible_owners() {
    let mut source = "function borrow(s : Square) : Square = s\n".to_owned();
    for i in 0..8 {
        source.push_str(&format!(
            "let p{i} := Square(1.0)\nlet mut a{i} := borrow(p{i})\n"
        ));
    }
    source.push_str("for (let i : Int = 0; i < 8; i = i + 1) {\n");
    for i in 0..7 {
        source.push_str(&format!("a{i}=a{}\n", i + 1));
    }
    source.push_str("}\n");
    good(&shapes(&format!("{source}a0.area()")));
    refuses(
        &shapes(&format!("{source}consume(p7)\na0.area()")),
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn deep_loops_without_changing_ownership_stabilize_without_replay() {
    let mut source = "function nested() : void {\n".to_owned();
    for i in 0..18 {
        source.push_str(&format!(
            "for (let i{i} : Int = 0; i{i} < 2; i{i} = i{i} + 1) {{\n"
        ));
    }
    source.push_str("let n := 1\n");
    source.push_str(&"}\n".repeat(19));
    good(&source);
}

#[test]
fn recursive_parameter_permutations_keep_every_possible_owner_borrowed() {
    let source = "function rotate(a : Square,b : Square,c : Square,again : Bool) : Square = if again then rotate(b,c,a,false) else a\n";
    for owner in ["a", "b", "c"] {
        refuses(
            &shapes(&format!(
                "{source}let a := Square(1.0)\nlet b := Square(2.0)\nlet c := Square(3.0)\nlet view := rotate(a,b,c,true)\nconsume({owner})\nview.area()"
            )),
            "E_BORROW_CONFLICT",
        );
    }
}

#[test]
fn move_lambdas_copy_borrow_free_loop_items() {
    // An Int read from a loop is copied into the lambda, so the loop's borrow ends with it.
    good(
        "function keep(move f : Int -> Int) : Int -> Int = f\nlet mut fs : Array[Int -> Int] = Array.empty()\nfor (i in range(0, 3)) { fs.append(keep(move x => x + i)) }",
    );
    good(
        "function keep(move f : Int -> Int) : Int -> Int = f\nlet mut fs : Array[Int -> Int] = Array.empty()\nfor (n in [1, 2, 3]) { fs.append(keep(move x => x + n)) }",
    );
    // A class item is still borrowed from its list, so a move lambda cannot take it.
    refuses(
        &counter(
            "function keep(move f : () -> Int) : () -> Int = f\nlet cs := [Counter()]\nlet mut fs : Array[() -> Int] = Array.empty()\nfor (c in cs) { fs.append(keep(move () => c.current())) }",
        ),
        "E_MOVE_BORROWED",
    );
}

#[test]
fn borrowing_lambdas_cannot_escape_without_move() {
    refuses(
        "function adder(n : Int) : Int -> Int = x => x + n",
        "E_LAMBDA_ESCAPE",
    );
    good("function adder(n : Int) : Int -> Int = move x => x + n");
    good("function double() : Int -> Int = x => x * 2");
    refuses(
        "function adder(n : Int) : Int -> Int { let add := x => x + n\nadd }",
        "E_LAMBDA_ESCAPE",
    );
    good("function apply(n : Int) : Int { let add := x => x + n\nadd(1) }");
    refuses(
        &counter("let c := Counter()\nlet f := move () => c.current()\nc.current()"),
        "E_USE_AFTER_MOVE",
    );
    good(&counter(
        "let c := Counter()\nlet f := () => c.current()\nprint(f())\nc.current()",
    ));
    refuses(
        &counter("let c := Counter()\nlet f := () => own(c)"),
        "E_MOVE_BORROWED",
    );
    refuses(
        &counter("let c := Counter()\nlet f := () => c.current()\nown(c)\nprint(f())"),
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn changing_an_owner_while_a_borrow_is_used_is_refused() {
    let grow = "class Tile { public var side : double\nnew(side : double) { this.side = side }\npublic mut function grow() : void { this.side = this.side * 2.0 }\npublic function area() : double = this.side * this.side }\nclass View { public var tile : &Tile\nnew(tile : Tile) { this.tile = tile }\npublic function area() : double = this.tile.area() }\n";
    refuses(
        &format!("{grow}let t := Tile(1.0)\nlet v := View(t)\nt.grow()\nv.area()"),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &format!("{grow}let t := Tile(1.0)\nlet v := View(t)\nt.side = 3.0\nv.area()"),
        "E_BORROW_CONFLICT",
    );
    good(&format!(
        "{grow}let t := Tile(1.0)\nlet v := View(t)\nv.area()\nt.grow()"
    ));
}

const TILE: &str = "class Tile { public var side : double\nnew(side : double) { this.side = side }\npublic mut function grow() : void { this.side = this.side * 2.0 }\npublic function area() : double = this.side * this.side }\nclass View { public var tile : &Tile\nnew(tile : Tile) { this.tile = tile }\npublic function area() : double = this.tile.area() }\n";

#[test]
fn borrow_conflicts_follow_loops() {
    refuses(
        &format!(
            "{TILE}let t := Tile(1.0)\nlet v := View(t)\nfor (i in [1, 2]) {{ v.area()\nt.grow() }}"
        ),
        "E_BORROW_CONFLICT",
    );
    good(&format!(
        "{TILE}let t := Tile(1.0)\nfor (i in [1, 2]) {{ let v := View(t)\nv.area()\nt.grow() }}"
    ));
}

#[test]
fn generic_receivers_and_function_values_may_return_borrows() {
    let holder = "trait Holder { function get() : Square }\nclass Keeper { has Holder\npublic final square : &Square\nnew(square : Square) { this.square = square }\npublic function get() : Square = this.square }\n";
    good(&shapes(&format!(
        "{holder}function pick[T : Holder](h : T) : Square = h.get()"
    )));
    refuses(
        &shapes(&format!(
            "{holder}function pick[T : Holder](h : T) : Square = h.get()\nfunction make() : Square {{ let s := Square(1.0)\nlet k := Keeper(s)\npick(k) }}"
        )),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &shapes(
            "function apply(f : Square -> Square, s : Square) : Square = f(s)\nfunction make() : Square { let s := Square(1.0)\napply(x => x, s) }",
        ),
        "E_BORROW_ESCAPE",
    );
}

#[test]
fn lazy_sequences_keep_the_lambdas_they_were_given() {
    refuses(
        "let make := (n : Int) => [1, 2].map(x => x * n)",
        "E_LAMBDA_ESCAPE",
    );
    good("let make := (n : Int) => [1, 2].map(x => x * n).toList()");
}

#[test]
fn values_holding_borrows_cannot_be_handed_over() {
    refuses(
        &shapes(
            "function keep(move p : Panel) : void {}\nlet s := Square(1.0)\nlet p := Panel(s)\nkeep(p)",
        ),
        "E_MOVE_BORROWED",
    );
}

#[test]
fn mixed_subclass_results_keep_each_possible_owner_borrowed() {
    let source = "class Figure {public var n : Int\nnew() {this.n=0}}\nclass Square extends Figure {new() {this.n=1}}\nfunction choose(a : Figure,b : Figure,flag : Bool) : Figure = if flag then a else b\nfunction consume(move s : Square) : void {}\n";
    refuses(
        &format!(
            "{source}let square:=Square()\nlet base:=Figure()\nlet view:=choose(square,base,true)\nconsume(square)\nview.n"
        ),
        "E_BORROW_CONFLICT",
    );
    good(&format!(
        "{source}let square:=Square()\nlet base:=Figure()\nlet view:=choose(square,base,true)\nprint(view.n)\nconsume(square)"
    ));
    refuses(
        &format!(
            "{source}function escape(base : Figure) : Figure {{let square:=Square()\nchoose(square,base,true)}}"
        ),
        "E_BORROW_ESCAPE",
    );
}

#[test]
fn omitted_default_arguments_keep_temporary_borrows_visible() {
    let source = "class Point {public final label : String\nnew(label : String) {this.label=label}}\nfunction identity(p : Point = Point(\"fresh\")) : Point = p\n";
    refuses(
        &format!("{source}function make() : Point = identity()"),
        "E_BORROW_TEMPORARY",
    );
    good(&format!(
        "{source}let p:=identity()\nprint(p.label)\nfunction text() : String = identity().label"
    ));
    let list = "function first(values : List[Point] = [Point(\"item\")]) : Point = match values { [item, ..rest] => item, [] => Point(\"empty\"), }\n";
    refuses(
        &format!("{source}{list}function make() : Point = first()"),
        "E_BORROW_TEMPORARY",
    );
    good(&format!(
        "{source}function own(move p : Point = Point(\"owned\")) : Point = p\nfunction make() : Point = own()"
    ));
    refuses(
        &format!(
            "{source}class Panel {{public final point : &Point\nnew(point : Point = Point(\"view\")) {{this.point=point}}}}\nfunction make() : Panel = Panel()"
        ),
        "E_BORROW_TEMPORARY",
    );
}

#[test]
fn defaults_borrowing_script_values_keep_their_actual_owner() {
    let source = "class Point {public final label : String\nnew(label : String) {this.label=label}}\nlet point:=Point(\"global\")\nfunction identity(p : Point = point) : Point = p\nfunction make() : Point = identity()\nfunction consume(move p : Point) : void {}\n";
    good(&format!(
        "{source}let view:=make()\nprint(view.label)\nconsume(point)"
    ));
    refuses(
        &format!("{source}let view:=make()\nconsume(point)\nprint(view.label)"),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &format!("{source}function take(move p : Point = point) : void {{}}\ntake()"),
        "E_MOVE_BORROWED",
    );
    let getter =
        "function get() : Point = point\nfunction indirect(p : Point = get()) : Point = p\n";
    good(&format!(
        "{source}{getter}function view() : Point = indirect()\nprint(view().label)"
    ));
    refuses(
        &format!("{source}{getter}function take(move p : Point = get()) : void {{}}\ntake()"),
        "E_MOVE_BORROWED",
    );
}

#[test]
fn recursive_default_expansion_has_a_bounded_refusal() {
    refuses(
        "function recursive(n : Int = recursive()) : Int = n\nrecursive()",
        "E_DEFAULT_RECURSION",
    );
    refuses(
        "function a(n : Int = b()) : Int = n\nfunction b(n : Int = a()) : Int = n\na()",
        "E_DEFAULT_RECURSION",
    );
    good("function step(n : Int = step(1)) : Int = n + 1\nprint(step())");
}

#[test]
fn borrows_cannot_leave_inner_blocks_or_a_guard() {
    refuses(
        &shapes(
            "function same(s : Square) : Square = s\nlet view := { let owner := Square(2.0)\nsame(owner) }\nview.area()",
        ),
        "E_BORROW_ESCAPE",
    );
    good(&shapes(
        "let owner := { let local := Square(2.0)\nlocal }\nowner.area()",
    ));
    refuses(
        &shapes("let panel := { let owner := Square(2.0)\nPanel(owner) }\npanel.area()"),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &shapes(
            "function get(m : Mutex[Square]) : Square or Error with Effects { using g := m.lock()? { g.value } }",
        ),
        "E_BORROW_ESCAPE",
    );
}
#[test]
fn persistent_map_copy_handles_still_keep_payload_borrows_tied_to_storage() {
    refuses(
        &shapes(
            "function bad() : Option[&Square] { let map := Map(\"a\" => Square(2.0))\nmap.get(\"a\") }",
        ),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &shapes(
            "let mut map := Map(\"a\" => Square(2.0))\nlet item := map.get(\"a\")\nmap = Map(\"b\" => Square(3.0))\nmatch item { Some(s) => s.area(), None => 0.0, }",
        ),
        "E_BORROW_CONFLICT",
    );
    good(&shapes(
        "function get(map : Map[String, Square]) : Option[&Square] = map.get(\"a\")\nlet map := Map(\"a\" => Square(2.0))\nlet item := get(map)\nmatch item { Some(s) => s.area(), None => 0.0, }",
    ));
}

#[test]
fn read_only_collection_items_do_not_become_owned_return_values() {
    refuses(
        &shapes(
            "function bad() : Square {let local := [Square(2.0)]\nmatch local {[square] => square,_ => Square(0.0),}}",
        ),
        "E_BORROW_ESCAPE",
    );
    good(&shapes(
        "function first(values : List[Square]) : Square = match values {[square] => square,_ => Square(0.0),}\nlet values := [Square(2.0)]\nlet view := first(values)\nview.area()",
    ));
}
#[test]
fn named_functions_check_captured_owners_at_call_sites() {
    refuses(
        &shapes(
            "let square := Square(2.0)\nfunction area() : double = square.area()\nconsume(square)\narea()",
        ),
        "E_USE_AFTER_MOVE",
    );
    refuses(
        &shapes(
            "let square := Square(2.0)\nfunction get() : Square = square\nlet view := get()\nconsume(square)\nview.area()",
        ),
        "E_BORROW_CONFLICT",
    );
    for owner in ["left", "right"] {
        refuses(
            &shapes(&format!(
                "let left := Square(1.0)\nlet right := Square(2.0)\nfunction first(stop : Bool) : double = if stop then left.area() else second(true)\nfunction second(stop : Bool) : double = if stop then right.area() else first(true)\nconsume({owner})\nfirst(false)\nsecond(false)"
            )),
            "E_USE_AFTER_MOVE",
        );
    }
}
#[test]
fn task_borrows_cannot_outlive_their_inner_owner_block() {
    refuses(
        &counter(
            "function run() : void with Effects { scope { if true { let local := Counter()\nspawn read(local) } } }",
        ),
        "E_SPAWN_RESULT",
    );
    refuses(
        &counter(
            "function inspect(c : Counter) : void {}\nfunction run() : void { scope { if true { let local := Counter()\nspawn inspect(local) } } }",
        ),
        "E_EFFECT_REQUIRED",
    );
    refuses(
        &counter(
            "function inspect(c : Counter) : void {}\nfunction run() : void with Effects { scope { if true { let local := Counter()\nspawn inspect(local) } } }",
        ),
        "E_TASK_LIFETIME",
    );
}

#[test]
fn pipes_preserve_returned_borrow_lifetimes() {
    refuses(
        &shapes(
            "function same(s : Square) : Square = s\nlet view := { let owner := Square(2.0)\nowner |> same }\nview.area()",
        ),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &shapes(
            "function same(s : Square) : Square = s\nlet owner := Square(2.0)\nlet view := owner |> same\nlet taken := owner\nview.area()",
        ),
        "E_BORROW_CONFLICT",
    );
}
#[test]
fn assigning_an_inner_borrow_to_an_outer_name_is_rejected() {
    refuses(
        &shapes(
            "let first := Square(1.0)\nlet mut panel := Panel(first)\n{ let inner := Square(2.0)\npanel = Panel(inner) }\npanel.area()",
        ),
        "E_BORROW_ESCAPE",
    );
}
#[test]
fn returned_borrows_do_not_grant_mutation_permission() {
    let counter = include_str!("../testdata/language/mutation.kes");
    refuses(
        &format!(
            "{counter}\nfunction view(c : Counter) : Counter = c\nlet c := Counter()\nlet borrowed := view(c)\nborrowed.increment()"
        ),
        "E_MUT_PARAMETER",
    );
    refuses(
        &format!(
            "{counter}\nfunction view(c : Counter) : Counter = c\nlet c := Counter()\nview(c).increment()"
        ),
        "E_MUT_PARAMETER",
    );
}

#[test]
fn persistent_iteration_does_not_detach_class_views_from_the_list_owner() {
    refuses(
        &shapes(
            "function first() : Square { let values := [Square(2.0)]\nfor (value in values) { return value }\nSquare(0.0) }",
        ),
        "E_BORROW_ESCAPE",
    );
    let counter = include_str!("../testdata/language/mutation.kes");
    refuses(
        &format!(
            "{counter}\nlet values := [Counter()]\nfor (value in values) {{ value.increment() }}"
        ),
        "E_MUT_PARAMETER",
    );
}

#[test]
fn results_of_borrowing_closures_keep_the_capture_owner() {
    refuses(
        &shapes(
            "let view := { let owner := Square(2.0)\nlet get := () => owner\nget() }\nview.area()",
        ),
        "E_BORROW_ESCAPE",
    );
    let counter = include_str!("../testdata/language/mutation.kes");
    refuses(
        &format!(
            "{counter}\nlet values := [Counter()]\nmatch values {{ [value] => value.increment(), _ => {{}}, }}"
        ),
        "E_MUT_PARAMETER",
    );
}

#[test]
fn lists_of_trait_object_views_keep_their_owners_borrowed() {
    let shape = "trait Area { function area() : double }\nclass Disk { has Area\nnew() {}\npublic function area() : double = 1.0 }\nfunction consume(move d : Disk) : void {}\n";
    good(&format!(
        "{shape}let d := Disk()\nlet views : List[&dyn Area] = [d]\nfor (v in views) {{ print(v.area()) }}\nprint(d.area())"
    ));
    refuses(
        &format!("{shape}let views : List[&dyn Area] = {{ let d := Disk()\n[d] }}\nviews"),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &format!("{shape}let d := Disk()\nlet views : List[&dyn Area] = [d]\nconsume(d)\nviews"),
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn method_values_borrow_their_receiver() {
    refuses(
        "class Counter {\n    var count : Int\n    new(count : Int) { this.count = count }\n    public function scaled(by : Int) : Int = this.count * by\n}\nfunction make() : Int -> Int {\n    let c := Counter(3)\n    c.scaled\n}",
        "E_LAMBDA_ESCAPE",
    );
    good(
        "class Counter {\n    var count : Int\n    new(count : Int) { this.count = count }\n    public function scaled(by : Int) : Int = this.count * by\n}\nfunction use(c : Counter) : Int {\n    let f := c.scaled\n    f(2)\n}",
    );
}

#[test]
fn owned_array_views_prevent_overwrite_escape_and_transfer() {
    let header = "class Point {public final x : Int\nnew(x : Int) {this.x=x}}\n";
    refuses(
        &format!(
            "{header}let xs := Array.generate(2, i => Point(i))\nlet p := xs[0]\nxs[0] = Point(9)\nprint(p.x)"
        ),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &format!(
            "{header}function bad() : Point {{let xs := Array.generate(2, i => Point(i))\nxs[0]}}"
        ),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &format!(
            "{header}function take(move p : Point) : Int = p.x\nlet xs := Array.generate(2, i => Point(i))\nprint(take(xs[0]))"
        ),
        "E_MOVE_BORROWED",
    );
}

/// Q67: a dynamic traversal lends each class item only until its next step.
const STEP_POINT: &str = "class Point {\npublic final label : String\npublic var n : Int\nnew(label : String) {this.label=label\nthis.n=0}\npublic mut function bump() : void {this.n=this.n+1}\n}\nfunction consume(move p : Point) : String = p.label\n";

fn step(code: &str) -> String {
    format!("{STEP_POINT}{code}")
}

#[test]
fn dynamic_loop_items_are_read_only_and_cannot_outlive_their_step() {
    let header = "function f(mut values : &dyn Iterable(Item = Point))";
    refuses(
        &step(&format!(
            "{header} : void with Effects {{ for (p in values) {{ p.bump() }} }}"
        )),
        "E_MUT_PARAMETER",
    );
    refuses(
        &step(&format!(
            "{header} : String with Effects {{ for (p in values) {{ return consume(p) }}\n\"none\" }}"
        )),
        "E_MOVE_BORROWED",
    );
    refuses(
        &step(&format!(
            "{header} : Point with Effects {{ for (p in values) {{ return p }}\nPoint(\"none\") }}"
        )),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &step(&format!(
            "{header} : String with Effects {{ let mut kept := Point(\"x\")\nfor (p in values) {{ kept = p }}\nkept.label }}"
        )),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &step(&format!(
            "{header} : String with Effects {{ let mut get := () => \"x\"\nfor (p in values) {{ get = () => p.label }}\nget() }}"
        )),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &step(
            "function f[T : Iterable(Item = Point)](mut values : T) : Point with Effects { for (p in values) { return p }\nPoint(\"x\") }",
        ),
        "E_BORROW_ESCAPE",
    );
    good(&step(&format!(
        "{header} : List[String] with Effects = [p.label for p in values]"
    )));
    good(&step(&format!(
        "{header} : List[Point] with Effects = values.toList()"
    )));
    good(&step(
        "function f(mut values : &dyn Iterable(Item = Int)) : Int with Effects { for (n in values) { return n }\n0 }",
    ));
    // A concrete List keeps lending its own elements, so they may be returned.
    good(&step(
        "function f(values : List[Point], fallback : Point) : Point { for (p in values) { return p }\nfallback }",
    ));
}

#[test]
fn hidden_cursor_items_end_when_the_cursor_advances() {
    refuses(
        &step(
            "function f(mut values : &dyn Iterable(Item = Point)) : String with Effects { let cursor := values.items()\nlet Some(p) := cursor.next() otherwise { return \"none\" }\nlet Some(q) := cursor.next() otherwise { return \"none\" }\np.label }",
        ),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &step(
            "function f(mut values : &dyn Iterable(Item = Point)) : String with Effects { let cursor := values.items()\nlet first := cursor.next()\nlet second := cursor.next()\nmatch first { Some(p) => p.label, None => \"none\", } }",
        ),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &step(
            "function f(mut c : &dyn Iterator(Item = Point)) : String with Effects { let Some(p) := c.next() otherwise { return \"none\" }\nlet Some(q) := c.next() otherwise { return \"none\" }\np.label }",
        ),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &step(
            "function f(mut c : &dyn Iterator(Item = Point)) : Point with Effects { let Some(p) := c.next() otherwise { return Point(\"none\") }\np }",
        ),
        "E_BORROW_ESCAPE",
    );
    good(&step(
        "function f(mut values : &dyn Iterable(Item = Point)) : List[String] with Effects { let cursor := values.items()\nlet Some(p) := cursor.next() otherwise { return [] }\nlet label := p.label\nlet Some(q) := cursor.next() otherwise { return [label] }\n[label, q.label] }",
    ));
    good(&step(
        "function f(mut c : &dyn Iterator(Item = Point)) : Int with Effects { let mut n := 0\nwhile true { let Some(p) := c.next() otherwise { break }\nn = n + p.n }\nn }",
    ));
}

#[test]
fn mutable_field_aliases_keep_their_earlier_and_branch_owners() {
    let holder = "class Holder {public final square : Square\nnew(move square : Square) {this.square=square}}\nfunction take(move h : Holder) : void {}\n";
    for owner in ["left", "right"] {
        refuses(
            &shapes(&format!(
                "{holder}let left := Holder(Square(1.0))\nlet right := Holder(Square(2.0))\nlet mut view := left.square\nif false {{view=right.square}}\ntake({owner})\nview.area()"
            )),
            "E_BORROW_CONFLICT",
        );
    }
    refuses(
        &shapes(&format!(
            "{holder}let left := Holder(Square(1.0))\nlet right := Holder(Square(2.0))\nlet mut view := left.square\nlet old := view\nview=right.square\ntake(left)\nold.area()"
        )),
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn mutations_through_a_changing_alias_protect_other_borrows() {
    let pair = "class Pair {public var left : Counter\npublic var right : Counter\nnew() {this.left=Counter()\nthis.right=Counter()}}\nlet pair := Pair()\nlet mut view := pair.left\nif false {view=pair.right}\n";
    refuses(
        &counter(&format!(
            "{pair}let other := pair.left\nview.increment()\nread(other)"
        )),
        "E_BORROW_CONFLICT",
    );
    good(&counter(&format!("{pair}view.increment()\nread(view)")));
}

#[test]
fn mutable_parameters_keep_their_field_and_returned_views_borrowed() {
    let pair = "class Pair {public var left : Counter\nnew() {this.left=Counter()}\npublic function get() : Counter = this.left}\n";
    for body in [
        "let view := pair.left\npair.left=Counter()\nread(view)",
        "let view := pair.get()\npair.left=Counter()\nread(view)",
        "let mut view := pair.left\nlet other := pair.left\nview.increment()\nread(other)",
    ] {
        refuses(
            &counter(&format!(
                "{pair}function bad(mut pair : Pair) : Int {{{body}}}"
            )),
            "E_BORROW_CONFLICT",
        );
    }
    good(&counter(&format!(
        "{pair}function good(mut pair : Pair) : Int {{let view := pair.get()\nread(view)\npair.left=Counter()\nread(pair.left)}}"
    )));
}

#[test]
fn tasks_check_the_possible_owners_of_changing_aliases() {
    let pair = "class Pair {public var left : Counter\npublic var right : Counter\nnew() {this.left=Counter()\nthis.right=Counter()}}\nfunction change(mut c : Counter) : void = c.increment()\nfunction inspect(c : Counter) : void {let n := read(c)}\nfunction takePair(move pair : Pair) : void {}\nlet pair := Pair()\nlet mut view := pair.left\nif false {view=pair.right}\n";
    for body in [
        "spawn change(view)\nspawn inspect(pair.left)",
        "spawn change(view)\nread(pair.left)",
        "spawn inspect(view)\ntakePair(pair)",
    ] {
        refuses(
            &counter(&format!("{pair}scope {{{body}}}")),
            "E_TASK_CONFLICT",
        );
    }
    good(&counter(
        "class Pair {public var left : Counter\npublic var right : Counter\nnew() {this.left=Counter()\nthis.right=Counter()}}\nfunction change(mut c : Counter) : void = c.increment()\nfunction inspect(c : Counter) : void {let n := read(c)}\nlet pair := Pair()\nlet view := pair.right\nscope {spawn change(view)\nspawn inspect(pair.left)}",
    ));
}

#[test]
fn deeply_nested_destructuring_keeps_the_collection_owner() {
    let depth = 40;
    let mut literal = "Square(2.0)".to_owned();
    for _ in 0..depth {
        literal = format!("[{literal}]");
    }
    let mut lines = vec![format!("let local := {literal}")];
    for i in 1..=depth {
        let previous = if i == 1 {
            "local".to_owned()
        } else {
            format!("a{}", i - 1)
        };
        lines.push(format!(
            "let [a{i}] := {previous} otherwise {{ return Square(0.0) }}"
        ));
    }
    let body = lines.join("\n");
    refuses(
        &shapes(&format!("function bad() : Square {{\n{body}\na{depth}\n}}")),
        "E_BORROW_ESCAPE",
    );
    let read = body.replace("return Square(0.0)", "return 0.0");
    good(&shapes(&format!(
        "function area() : double {{\n{read}\na{depth}.area()\n}}"
    )));
}

#[test]
fn a_value_put_into_a_new_box_is_handed_over() {
    let shapes = "trait Shape {\nfunction area() : double\n}\nclass Square {\nhas Shape\npublic final side : double\nnew(side : double) {this.side = side}\npublic function area() : double = this.side * this.side\n}\nfunction look(s : Box[dyn Shape]) : double = s.area()\n";
    for body in [
        "let sq := Square(4.0)\nlet xs : List[Box[dyn Shape]] = [sq]\nsq.area()",
        "let sq := Square(4.0)\nlook(sq)\nsq.area()",
        "let sq := Square(4.0)\nlet b : Box[dyn Shape] = sq\nsq.area()",
    ] {
        refuses(&format!("{shapes}{body}"), "E_USE_AFTER_MOVE");
    }
    refuses(
        &format!(
            "{shapes}function f(s : Square) : double {{let b : Box[dyn Shape] = s\nb.area()}}"
        ),
        "E_MOVE_BORROWED",
    );
    good(&format!(
        "{shapes}let sq := Square(4.0)\nlet n := sq.area()\nlet xs : List[Box[dyn Shape]] = [sq, Square(1.0)]\nlook(Square(2.0))"
    ));
}

#[test]
fn unicode_combining_names_keep_borrow_and_move_permissions() {
    good(&shapes(
        "function calcul(p : Square) : double {let f : Square -> double = carré́ => carré́.area()\nf(p)}",
    ));
    good(&shapes(
        "let carré́ := Square(2.0)\nlet panneaú := Panel(carré́)\npanneaú.area()",
    ));
    refuses(
        &shapes(
            "let carré́ := Square(2.0)\nlet panneaú := Panel(carré́)\nconsume(carré́)\npanneaú.area()",
        ),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &shapes("let carré́ := Square(2.0)\nconsume(carré́)\ncarré́.area()"),
        "E_USE_AFTER_MOVE",
    );
}

#[test]
fn earlier_copied_default_parameters_do_not_hide_temporary_or_global_loans() {
    good(include_str!("../testdata/language/dependentdefaults.kes"));
    refuses(
        "class Point {new(label : String) {}}\nfunction identity(n : Int, p : Point = Point(n.text())) : Point = p\nfunction bad() : Point = identity(1)",
        "E_BORROW_TEMPORARY",
    );
}

#[test]
fn reusable_partials_cannot_consume_noncopyable_captures() {
    let source = "class Point {new() {}}\nfunction take(move p : Point,n : Int) : Int = n\nfunction identity(move p : Point) : Point = p\nclass Factory {new() {}\npublic function take(move p : Point,n : Int) : Int = n}\nenum Pair {Hold(Point,Int)}\n";
    for code in [
        "let p:=Point()\nlet f:=take(p,_)",
        "let p:=Point()\nlet f:=take(n=_,p=p)",
        "let p:=Point()\nlet f:=take(p |> identity,_)",
        "let f:=take(Point(),_)",
        "let factory:=Factory()\nlet p:=Point()\nlet f:=factory.take(p,_)",
        "let p:=Point()\nlet f:=Pair.Hold(p,_)",
        "function make(move p : Point) : Int -> Int = take(p,_)",
    ] {
        refuses(&format!("{source}{code}"), "E_PARTIAL_MOVE_CAPTURE");
    }
    good(&format!(
        "{source}let f:=take(_,_)\nf(Point(),1)\nf(Point(),2)"
    ));
    good(
        "function take(move value : String,n : Int) : String=value\nlet f:=take(\"a\"+\"b\",_)\nprint(f(1))\nprint(f(2))",
    );
    good(
        "class Point {new() {}}\nfunction take(n : Int,move p : Point=Point()) : Int=n\nlet f:=take(_)\nprint(f(1))\nprint(f(2))",
    );
}

const CALLBACKS: &str = "class Point {public final label : String\nnew(label : String) {this.label=label}\npublic function read(n : Int) : String=this.label}\nfunction keep(f : Int -> String) : Int -> String=f\nfunction relay(f : Int -> String) : Int -> String=keep(f)\n";

#[test]
fn returned_function_parameters_keep_their_capture_owners() {
    for body in [
        "keep((n : Int) => p.label)",
        "relay(p.read)",
        "let f:=relay((n : Int) => p.label)\nf",
    ] {
        refuses(
            &format!(
                "{CALLBACKS}function bad() : Int -> String {{let p:=Point(\"heap\"+\" label\")\n{body}}}"
            ),
            "E_LAMBDA_ESCAPE",
        );
    }
    good(&format!(
        "{CALLBACKS}function good() : Int -> String {{let p:=Point(\"owned\")\nrelay(move (n : Int) => p.label)}}"
    ));
    good(&format!(
        "{CALLBACKS}function local(p : Point) : String {{let f:=relay(p.read)\nf(1)}}"
    ));
    good(
        "function keep[T](f : Int -> T) : Int -> T=f\nfunction make() : Int -> String {let f:=move (n : Int) => n.text()\nkeep(f)}",
    );
}

#[test]
fn stored_callbacks_keep_capture_loans_and_setters_require_owned_captures() {
    let header = format!(
        "{CALLBACKS}class Holder {{public var f : Int -> String\nnew(f : Int -> String) {{this.f=f}}}}\nfunction wrap(f : Int -> String) : Holder=Holder(f)\nfunction unwrap(f : Int -> String) : Int -> String=Holder(f).f\n"
    );
    for body in ["wrap(p.read)", "Holder(p.read)"] {
        refuses(
            &format!("{header}function bad() : Holder {{let p:=Point(\"heap\")\n{body}}}"),
            "E_BORROW_ESCAPE",
        );
    }
    for (body, code) in [
        ("unwrap(p.read)", "E_LAMBDA_ESCAPE"),
        ("let h:=Holder(p.read)\nh.f", "E_BORROW_ESCAPE"),
    ] {
        refuses(
            &format!("{header}function bad() : Int -> String {{let p:=Point(\"heap\")\n{body}}}"),
            code,
        );
    }
    refuses(
        "class Holder {var f : Int -> Int\nnew(move f : Int -> Int) {this.f=f}\npublic mut function set(f : Int -> Int) : void {this.f=f}}",
        "E_MOVE_BORROWED",
    );
    good(
        "class Holder {var f : Int -> Int\nnew(move f : Int -> Int) {this.f=f}\npublic mut function set(move f : Int -> Int) : void {this.f=f}}",
    );
    good(&format!(
        "{header}function read(p : Point) : String {{let h:=wrap(p.read)\nh.f(1)}}"
    ));
}

#[test]
fn callbacks_inside_copied_collections_and_factories_keep_capture_loans() {
    let header = format!(
        "{CALLBACKS}function collect(f : Int -> String) : List[Int -> String]=[1].map(n => keep(f)).toList()\nfunction generate(f : Int -> String) : Array[Int -> String]=Array.generate(2,n => keep(f))\n"
    );
    for (ty, body) in [
        ("List[Int -> String]", "collect(p.read)"),
        ("Array[Int -> String]", "generate(p.read)"),
    ] {
        refuses(
            &format!("{header}function bad() : {ty} {{let p:=Point(\"heap\")\n{body}}}"),
            "E_BORROW_ESCAPE",
        );
    }
    refuses(
        "function wrap(f : Int -> String) : Int -> String=move (n : Int) => f(n)",
        "E_LAMBDA_ESCAPE",
    );
    good("function wrap(move f : Int -> String) : Int -> String=move (n : Int) => f(n)");
    good(&format!(
        "{header}function make() : List[Int -> String] {{let p:=Point(\"owned\")\ncollect(move (n : Int) => p.label)}}"
    ));
    good(
        "function copy(move fs : List[Int -> String]) : List[Int -> String]=fs\nfunction label(n : Int) : String=n.text()\nlet fs:=[label]\nlet again:=copy(fs)",
    );
}

#[test]
fn named_function_values_keep_transitive_script_capture_loans() {
    let header = "class Point {public final label : String\nnew(label : String) {this.label=label}}\nfunction consume(move p : Point) : void {}\nfunction keep(f : Int -> String) : Int -> String=f\nlet p:=Point(\"heap\"+\" label\")\nfunction read(n : Int) : String=p.label\n";
    for body in [
        "let f:=keep(read)\nconsume(p)\nf(1)",
        "let f:=read\nconsume(p)\nf(1)",
        "let saved:=read\nfunction second(n : Int) : String=saved(n)\nlet f:=keep(second)\nconsume(p)\nf(1)",
        "function factory(n : Int) : Int -> String=read\nlet maker:=factory\nlet f:=maker(1)\nconsume(p)\nf(1)",
    ] {
        refuses(&format!("{header}{body}"), "E_BORROW_CONFLICT");
    }
    refuses(
        &format!("{header}consume(p)\nlet f:=read\nf(1)"),
        "E_USE_AFTER_MOVE",
    );
    good(&format!(
        "{header}let f:=keep(read)\nprint(f(1))\nconsume(p)"
    ));
}

#[test]
fn call_arguments_hold_callback_owners_until_the_call_finishes() {
    let header = "class Point {public final label : String\nnew(label : String) {this.label=label}\npublic function read(n : Int) : String=this.label}\nfunction apply(f : Int -> String,move p : Point) : String=f(1)\nlet p:=Point(\"heap\")\nfunction read(n : Int) : String=p.label\n";
    for call in [
        "apply(read,p)",
        "apply(p.read,p)",
        "apply((n : Int) => p.label,p)",
    ] {
        refuses(&format!("{header}{call}"), "E_BORROW_CONFLICT");
    }
    good(&format!(
        "{header}let other:=Point(\"other\")\napply(read,other)"
    ));
    refuses(
        &format!("{header}function both(a : Point,move b : Point) : String=a.label\nboth(p,p)"),
        "E_BORROW_CONFLICT",
    );
    refuses(
        "class Point {public final label : String\nnew(label : String) {this.label=label}\npublic function eat(move other : Point) : String=this.label}\nlet p:=Point(\"heap\")\np.eat(p)",
        "E_BORROW_CONFLICT",
    );
    refuses(
        &counter("let c:=Counter()\nc.incrementBoth(c)"),
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn foreign_named_callbacks_pin_script_storage() {
    let header = "import python \"builtins\" as py\nclass Point {public final label : String\nnew(label : String) {this.label=label}}\nfunction consume(move p : Point) : void {}\nlet p:=Point(\"heap\")\nfunction read(n : Int) : String=p.label\n";
    for body in [
        "let result : String or Error=py.str(read)\nconsume(p)",
        "let saved:=read\nlet result : String or Error=py.str(saved)\nconsume(p)",
        "function export() : String or Error with Effects=py.str(read)\nlet result:=export()\nconsume(p)",
    ] {
        refuses(&format!("{header}{body}"), "E_BORROW_CONFLICT");
    }
    good(&format!(
        "{header}let result : String or Error=py.str(read)\nprint(p.label)"
    ));
}

#[test]
fn reusable_move_lambdas_cannot_return_their_noncopyable_captures() {
    let header =
        "class Point {public final label : String\nnew(label : String) {this.label=label}}\n";
    for body in [
        "let p:=Point(\"heap\")\nlet f:=move () => p",
        "function make(move p : Point) : () -> Point=move () => p",
        "enum Held {Value(Point)}\nlet held:=Held.Value(Point(\"heap\"))\nlet f:=move () => held",
        "let p:=Point(\"heap\")\nlet f:=move () => {let result:=p\nresult}",
    ] {
        refuses(&format!("{header}{body}"), "E_LAMBDA_ESCAPE");
    }
    good(&format!(
        "{header}function make() : () -> Point {{let p:=Point(\"heap\")\nmove () => Point(p.label)}}"
    ));
    good("function make() : () -> String {let text:=\"a\"+\"b\"\nmove () => text}");
}

#[test]
fn nested_move_captures_cannot_consume_an_outer_closures_owner() {
    let header =
        "class Point {public final label : String\nnew(label : String) {this.label=label}}\n";
    refuses(
        &format!("{header}let p:=Point(\"heap\")\nlet outer:=move () => move () => p.label"),
        "E_MOVE_BORROWED",
    );
    refuses(
        &format!("{header}let p:=Point(\"heap\")\nlet outer:=() => move () => p.label"),
        "E_MOVE_BORROWED",
    );
    good(&format!(
        "{header}let outer:=() => {{let p:=Point(\"fresh\")\nmove () => p.label}}"
    ));
    good("let text:=\"copied\"+\" value\"\nlet outer:=move () => move () => text");
    refuses(
        &format!(
            "{header}let p:=Point(\"heap\")\nfunction make() : () -> String=move () => p.label"
        ),
        "E_LAMBDA_ESCAPE",
    );
    good(&format!(
        "{header}let p:=Point(\"heap\")\nfunction read() : String {{let f:=move () => p.label\nf()}}\nprint(read())"
    ));
}

#[test]
fn stored_borrows_survive_global_views_and_container_factories() {
    let header = "class Point {public final label : String\nnew(label : String) {this.label=label}}\nclass Panel {public final point : &Point\nnew(point : Point) {this.point=point}}\nfunction consume(move p : Point) : void {}\n";
    refuses(
        &format!(
            "{header}let p:=Point(\"heap\")\nlet panel:=Panel(p)\nfunction point() : Point=panel.point\nlet view:=point()\nconsume(p)\nview.label"
        ),
        "E_BORROW_CONFLICT",
    );
    let array = "function panels(p : Point) : Array[Panel]=Array.generate(2,i => Panel(p))\n";
    refuses(
        &format!(
            "{header}{array}function bad() : Array[Panel] {{let p:=Point(\"heap\")\npanels(p)}}"
        ),
        "E_BORROW_ESCAPE",
    );
    good(&format!(
        "{header}{array}let p:=Point(\"heap\")\nlet values:=panels(p)\nprint(values[0].point.label)"
    ));
    refuses(
        &format!(
            "{header}function bad() : () -> String {{let p:=Point(\"heap\")\nlet xs : List[&Point]=[p]\nmove () => match xs {{[q,..rest]=>q.label,[]=>\"empty\"}}}}"
        ),
        "E_LAMBDA_ESCAPE",
    );
}

#[test]
fn trait_views_borrow_source_storage_and_cannot_return_copied_parameters() {
    let header = "class Point {has Text\npublic final label : String\nnew(label : String) {this.label=label}\npublic function text() : String=this.label}\nfunction consume(move p : Point) : void {}\n";
    good(&format!(
        "{header}let p:=Point(\"heap\")\nlet view : &dyn Text=p\nprint(p.label)\nview.text()"
    ));
    refuses(
        &format!("{header}let p:=Point(\"heap\")\nlet view : &dyn Text=p\nconsume(p)\nview.text()"),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &format!(
            "{header}function bad() : &dyn Text {{let p:=Point(\"heap\")\nlet view : &dyn Text=p\nview}}"
        ),
        "E_BORROW_ESCAPE",
    );
    for ty in ["Int", "String", "List[Int]"] {
        refuses(
            &format!("function bad(value : {ty}) : &dyn Text=value"),
            "E_BORROW_ESCAPE",
        );
    }
    refuses(
        "function bad[T : Text](value : T) : &dyn Text=value",
        "E_BORROW_ESCAPE",
    );
    refuses(
        "const VALUE : Int=3\nfunction bad() : &dyn Text=VALUE",
        "E_BORROW_TEMPORARY",
    );
    refuses("let f : Int -> &dyn Text=(n : Int) => n", "E_BORROW_ESCAPE");
    refuses(
        "class View {final value : &dyn Text\nnew(value : Int) {this.value=value}}",
        "E_BORROW_ESCAPE",
    );
    refuses(
        &format!("{header}function bad() : (&dyn Text) or Error=Point(\"temporary\")"),
        "E_BORROW_TEMPORARY",
    );
    refuses(
        "function bad(value : Int) : (&dyn Text) or Error=value",
        "E_BORROW_ESCAPE",
    );
    good(&format!(
        "{header}function view(value : Point) : &dyn Text=value\nlet p:=Point(\"heap\")\nlet v:=view(p)\nv.text()"
    ));
    good(
        "function identity(value : &dyn Text) : &dyn Text=value\nlet text:=\"heap\"+\" text\"\nlet view:=identity(text)\nview.text()\nprint(text)",
    );
}

#[test]
fn named_calls_and_returned_wrappers_do_not_hide_captured_storage() {
    let header = "class Point {public final label : String\nnew(label : String) {this.label=label}}\nclass Panel {public final point : &Point\nnew(point : Point) {this.point=point}}\nfunction consume(move p : Point) : void {}\n";
    refuses(
        &format!("{header}let p:=Point(\"heap\")\nlet factory:=move () => Panel(p)"),
        "E_LAMBDA_ESCAPE",
    );
    refuses(
        &format!(
            "{header}let p:=Point(\"heap\")\nfunction read() : String=p.label\nlet f:=move () => read()\nconsume(p)\nf()"
        ),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &format!(
            "{header}let p:=Point(\"heap\")\nfunction read() : String=p.label\nlet f:=move () => p.label + read()"
        ),
        "E_MOVE_BORROWED",
    );
    refuses(
        "function make(move text : String) : () -> &dyn Text=move () => text",
        "E_LAMBDA_ESCAPE",
    );
}

#[test]
fn bigint_values_copy_like_other_numbers() {
    good(
        "function consume(move value : BigInt) : void {}\nlet number : BigInt=1000000000000000000000\nconsume(number)\nprint(number)",
    );
    good("let a : BigInt=1000000000000000000000\nlet b := a\nlet both := [a, b, a]\nprint(both)");
    good(
        "function identity(value : BigInt) : BigInt=value\nlet number : BigInt=1000000000000000000000\nlet view:=identity(number)\nprint(view)\nprint(number)",
    );
}

#[test]
fn if_and_match_arms_that_exclude_each_other_do_not_conflict() {
    good(
        r#"enum Tree[T] {
    Leaf
    Node(T, Tree[T], Tree[T])
}
function insert(move tree : Tree[Int], value : Int) : Tree[Int] = match tree {
    Leaf => Node(value, Leaf, Leaf),
    Node(current, left, right) => if value < current {
        Node(current, insert(left, value), right)
    } else {
        Node(current, left, insert(right, value))
    },
}
"#,
    );
}

#[test]
fn a_return_that_holds_the_move_ends_the_frame_before_later_uses() {
    good(
        r#"enum Tree[T] {
    Leaf
    Node(T, Tree[T], Tree[T])
}
function insert(move tree : Tree[Int], value : Int) : Tree[Int] = match tree {
    Leaf => Node(value, Leaf, Leaf),
    Node(current, left, right) => {
        if value < current {
            return Node(current, insert(left, value), right)
        }
        return Node(current, left, insert(right, value))
    },
}
"#,
    );
}

#[test]
fn a_borrow_used_after_a_change_in_one_branch_still_conflicts() {
    refuses(
        r#"class Square {
    public final side : double
    new(side : double) { this.side = side }
}
let mut squares : Array[Square] = Array.empty()
squares.append(Square(1.0))
let flag := true
let top := squares.first()
if flag {
    squares.append(Square(2.0))
}
match top {
    Some(s) => print(s.side),
    None => print(0.0),
}
"#,
        "E_BORROW_CONFLICT",
    );
    refuses(
        r#"class Square {
    public final side : double
    new(side : double) { this.side = side }
}
let mut squares : Array[Square] = Array.empty()
squares.append(Square(1.0))
let flag := true
let top := squares.first()
if flag {
    squares.append(Square(2.0))
    match top {
        Some(s) => print(s.side),
        None => print(0.0),
    }
}
"#,
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn a_borrow_used_in_the_other_branch_does_not_conflict() {
    good(
        r#"class Square {
    public final side : double
    new(side : double) { this.side = side }
}
let mut squares : Array[Square] = Array.empty()
squares.append(Square(1.0))
let flag := false
let top := squares.first()
if flag {
    squares.append(Square(2.0))
} else {
    match top {
        Some(s) => print(s.side),
        None => print(0.0),
    }
}
"#,
    );
}

#[test]
fn question_mark_on_a_borrowed_option_field_refuses_moving_the_child_out() {
    refuses(
        "class Node {\npublic var left : Option[Node]\nnew(move left : Option[Node]) { this.left = left }\npublic function take() : Option[Node] {\n    let child := this.left?\n    return Some(child)\n}\n}\n",
        "E_MOVE_BORROWED",
    );
}

const SITE: &str = "class Page {\npublic var id : String\npublic var tags : List[String]\nnew(id : String) {this.id = id\nthis.tags = [\"news\"]}\npublic mut function rename(label : String) : void {this.id = label}\n}\nclass Site {\npublic var page : Page\nnew() {this.page = Page(\"home\")}\n}\nfunction reopen(mut page : Page, id : String, tags : List[String]) : void {page.id = id\npage.tags = tags}\nfunction retitle(mut page : Page, move id : String) : void {page.id = id}\nlet site := Site()\n";
fn with_site(code: &str) -> String {
    format!("{SITE}{code}")
}

#[test]
fn copyable_reads_beside_a_mut_owner_are_allowed() {
    good(&with_site(
        "reopen(site.page, site.page.id, site.page.tags)",
    ));
    good(&with_site("site.page.rename(site.page.id)"));
    good(&with_site(
        "let id := site.page.id\nreopen(site.page, id, site.page.tags)",
    ));
    good(&with_site(
        "reopen(tags = site.page.tags, id = site.page.id, page = site.page)",
    ));
    good(&with_site("retitle(site.page, site.page.id)"));
}

#[test]
fn copyable_reads_that_name_the_mut_place_itself_stay_refused() {
    refuses(
        &with_site(
            "function both(mut id : String, other : String) : void {}\nboth(site.page.id, site.page.id)",
        ),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &with_site(
            "function two(mut page : Page, mut id : String) : void {}\ntwo(site.page, site.page.id)",
        ),
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn moving_an_owner_keeps_refusing_reads_of_its_fields() {
    refuses(
        &with_site(
            "function own(move page : Page, id : String) : void {}\nown(site.page, site.page.id)",
        ),
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn class_array_and_mutmap_reads_beside_a_mut_owner_stay_refused() {
    refuses(
        "class Node {\npublic var n : Int\nnew() {this.n = 0}\n}\nclass Tree {\npublic var child : Node\nnew() {this.child = Node()}\n}\nfunction swap(mut t : Tree, node : Node) : void {}\nlet t := Tree()\nswap(t, t.child)",
        "E_BORROW_CONFLICT",
    );
    refuses(
        "class Bag {\npublic var items : Array[String]\nnew() {this.items = Array.generate(1, i => \"x\")}\n}\nfunction fill(mut b : Bag, items : Array[String]) : void {}\nlet b := Bag()\nfill(b, b.items)",
        "E_BORROW_CONFLICT",
    );
    refuses(
        "class Holder {\npublic var m : MutMap[String, Int]\nnew() {this.m = MutMap()}\n}\nfunction fill(mut h : Holder, m : MutMap[String, Int]) : void {}\nlet h := Holder()\nfill(h, h.m)",
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn an_error_from_a_callback_belongs_to_the_caller() {
    // The callback can only call the lambda, and an Error holds no borrow.
    good(
        "function each(write : (String -> void or Error) -> void or Error) : Int or Error {\nlet n := 3\nlet outcome := write(text => if n == 3 { Error(text) } else { Error(f\"{n}\") })\nmatch outcome {\nError(e) => { return e },\n_ => {},\n}\nreturn n\n}",
    );
    good(
        "function pass(e : Error) : Error = e\nfunction made() : Error {\nlet e : Error = Error(\"x\")\nreturn pass(e)\n}",
    );
    let bad = |body: &str| {
        format!(
            "class Crate {{\npublic var n : Int\nnew(n : Int) {{ this.n = n }}\n}}\nenum Bad extends Error {{\nHeld(c : Crate)\n}}\n{body}"
        )
    };
    // An enum that cannot be copied is lent as an Error, so its owner has to stay alive.
    refuses(
        &bad(
            "function f(pick : Error -> Error) : Error {\nlet a := Bad.Held(Crate(3))\nreturn pick(a)\n}",
        ),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &bad(
            "function f(pick : Error -> Error) : Error {\nlet a := Bad.Held(Crate(3))\nlet kept := pick(a)\nreturn kept\n}",
        ),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &bad(
            "function pass(x : Error, pick : Error -> Error) : Error = pick(x)\nfunction f() : Error {\nlet a := Bad.Held(Crate(3))\nreturn pass(a, x => x)\n}",
        ),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &bad(
            "function f(pick : (() -> Error) -> Error) : Error {\nlet a := Bad.Held(Crate(3))\nreturn pick(() => a)\n}",
        ),
        "E_BORROW_ESCAPE",
    );
    // An object that the lambda returns is still a borrow.
    refuses(
        &bad(
            "function f(pick : (() -> Crate) -> Crate) : Crate {\nlet b := Crate(3)\nreturn pick(() => b)\n}",
        ),
        "E_BORROW_ESCAPE",
    );
}

#[test]
fn a_return_after_a_branch_that_borrows_is_seen() {
    let temp = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = temp.path().join("main.kes");
    std::fs::write(
        &file,
        "class Item { public var n : Int\n public new(n : Int) { this.n = n } }\n\
         function same(x : Item) : Item = x\n\
         function pick(a : Item, b : Item, first : Bool) : Item {\n\
             if first { same(a) } else { return b }\n\
             a\n\
         }\n\
         let a := Item(1)\nlet b := Item(2)\n\
         print(pick(a, b, true).n, pick(a, b, false).n, a.n, b.n)\n",
    )
    .unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .env("KESTREL_SANITIZE", "1")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "1 2 1 2\n",
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A part of an enum value reaches a function as a view, and a `match` may give a part of a
/// new value. Whatever keeps such a part must not read freed memory.
#[test]
fn a_part_of_a_value_can_be_kept_anywhere() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/language");
    for name in [
        "parts",
        "parts_kept",
        "match_views",
        "match_views_nested",
        "branch_views",
        "recursive_items",
        "trait_boxes",
        "this_views",
        "contract_facts",
        "function_places",
        "whole_unions",
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .arg("run")
            .arg(folder.join(name).with_extension("kes"))
            .env("KESTREL_SANITIZE", "1")
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            std::fs::read_to_string(folder.join(name).with_extension("out")).unwrap(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// `(n, m) = (3, 4)` changes `n` and `m` as two assignments do.
#[test]
fn a_tuple_assignment_keeps_the_borrow_rules() {
    for source in [
        "let mut n := 1\nlet mut m := 2\nlet f := () => n\n(n, m) = (3, 4)\nprint(f())",
        "let a : Array[Int] = Array.empty()\na.append(1)\nlet mut k := 0\nlet s := a.map(x => x * 2)\n(a[0], k) = (9, 1)\nprint(s.toList())",
    ] {
        let result = check(&parse_file("tuple.kes", source));
        assert!(
            result
                .diagnostics
                .iter()
                .any(|d| d.code == "E_BORROW_CONFLICT"),
            "{source}\n{:#?}",
            result.diagnostics
        );
    }
    let fine =
        "let mut n := 1\nlet mut m := 2\nlet f := () => n\nprint(f())\n(n, m) = (m, n)\nprint(n)";
    let result = check(&parse_file("tuple.kes", fine));
    assert!(result.is_ok(), "{:#?}", result.diagnostics);
}

/// The borrow rules hold for a value that a branch lends.
#[test]
fn a_branch_that_lends_keeps_the_borrow_rules() {
    let item = "class Item { public var n : Int\n public var inner : Option[Item]\n\
                public new(n : Int) { this.n = n\n this.inner = None } }\n\
                function same(a : Item) : Item = a\n\
                let mut p := Item(1)\nlet mut q := Item(2)\n";
    let program = |body: &str| format!("{item}{body}\n");
    refuses(
        &program("function set(a : Item, b : Item) : void { (if a.n > 0 { a } else { b }).n = 9 }"),
        "E_MUT_PARAMETER",
    );
    refuses(
        &program("let v := same(if p.n > 0 { p } else { q })\np = Item(3)\nprint(v.n)"),
        "E_BORROW_CONFLICT",
    );
    refuses(
        &program(
            "let v := p.inner\n(if p.n > 0 { p } else { q }).inner = None\nprint(match v { Some(_) => 1, None => 0 })",
        ),
        "E_BORROW_CONFLICT",
    );
}

/// An enum case and a built-in collection keep an object, so a subclass object does not fit.
#[test]
fn a_kept_object_has_exactly_its_class() {
    let classes = "class Item { public var n : Int\n public new(n : Int) { this.n = n } }\n\
                   class Big extends Item { public new(n : Int) { super(n) } }\n\
                   enum Slot { Full(Item), Empty }\n\
                   function look(i : Item) : Int = i.n\n";
    for body in [
        "let s := Full(Big(4))",
        "let s := Slot.Full(Big(4))",
        "let s := MutMap[Int, Item]()\ns.put(1, Big(4))",
    ] {
        refuses(&format!("{classes}{body}\n"), "E_CALL_ARGUMENTS");
    }
    good(&format!("{classes}print(look(Big(4)))\n"));
}

const SHELF: &str = "class Item {\npublic var n : Int\npublic new(n : Int) { this.n = n }\n}\nclass Shelf {\npublic var items : Array[Item]\npublic var other : Array[Item]\npublic var one : Option[Item]\npublic new() { this.items = Array.empty(); this.other = Array.empty(); this.one = None }\npublic function first() : Item = this.items[0]\nmut function clear() : void { this.items = Array.empty() }\nmut function pick(n : Int) : void { this.items = Array.empty() }\nmut function put(item : Item) : void { this.items = Array.empty() }\npublic mut function work(c : Bool) : Int {\n";

/// A method that reads a part of `this`, changes the object and reads the part again.
fn shelf(body: &str) -> String {
    format!("{SHELF}{body}\n}}\n}}\n")
}

#[test]
fn a_method_cannot_change_what_a_view_of_this_still_reads() {
    for body in [
        "let o := this.items[0]\nthis.items = Array.empty()\nreturn o.n",
        "let o := this.items[0]\nthis.clear()\nreturn o.n",
        "let o := this.items[0]\nthis.items.append(Item(1))\nreturn o.n",
        "let o := this.first()\nthis.clear()\nreturn o.n",
        "let me := this\nlet o := me.items[0]\nthis.items = Array.empty()\nreturn o.n",
        "match this.one { Some(o) => { this.one = None; return o.n }, None => { return 0 } }",
        "if let Some(o) := this.one { this.one = None; return o.n }\nreturn 0",
        "for (o in this.items) { this.items = Array.empty() }\nreturn 0",
        "for (o in this.items) { this.clear(); if c { continue }; return 1 }\nreturn 0",
        "let o := this.items[0]\nthis.put(o)\nreturn 0",
        "let h := () => { let o := this.items[0]; this.items = Array.empty(); o.n }\nreturn h()",
        "let o := this.items[0]\nlet h := () => { this.items = Array.empty() }\nh()\nreturn o.n",
        "let o := this.items[0]\nif c { this.clear() }\nreturn o.n",
        "let o := this.items[0]\nfor (i in 0..2) { if c { this.clear(); break } }\nreturn o.n",
        "let o := this.items[0]\nlet mut n := 0\nfor (i in 0..2) { if c { this.clear(); continue }; n += o.n }\nreturn n",
        "let o := this.items[0]\nif c { this.clear(); if o.n > 5 { return 1 } }\nreturn o.n",
    ] {
        refuses(&shelf(body), "E_BORROW_CONFLICT");
    }
    // The same rule for a variable that a function value captures.
    refuses(
        &format!(
            "{SHELF}return 0\n}}\n}}\nlet s := Shelf()\nlet h := () => {{ let o := s.items[0]; s.items = Array.empty(); o.n }}\nprint(h())"
        ),
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn a_method_can_change_this_once_its_views_are_done() {
    for body in [
        "let n := this.items[0].n\nthis.clear()\nreturn n",
        "let o := this.items[0]\nlet n := o.n\nthis.clear()\nreturn n",
        "let o := this.items[0]\nthis.other = Array.empty()\nreturn o.n",
        "let o := this.first()\nthis.other.append(Item(1))\nreturn o.n",
        "let o := this.items[0]\nthis.pick(o.n)\nreturn 0",
        "let o := this.items[0]\nif c { this.clear(); return 1 }\nreturn o.n",
        "for (o in this.items) { if o.n == 1 { this.clear(); return 1 } }\nreturn 0",
        "for (o in this.items) { if o.n == 1 { this.clear(); break } }\nreturn 0",
        "let mut n := 0\nfor (i in 0..2) { let o := this.items[i]; if c { this.clear(); continue }; n += o.n }\nreturn n",
        "for (o in this.items) { this.other.append(Item(o.n)) }\nreturn 0",
        "let o := this.items[0]\nthis.items.append(Item(o.n + 1))\nreturn 0",
    ] {
        good(&shelf(body));
    }
}

#[test]
fn an_extend_method_can_change_or_take_its_receiver() {
    let extended = |body: &str| {
        format!(
            "class Item {{\npublic var n : Int\npublic new(n : Int) {{ this.n = n }}\n}}\nextend Item {{\npublic function eat(move x : Item) : Int = x.n\npublic function same(x : Item) : Item = x\npublic function twin(x : Item) : Item = Item(x.n)\npublic function other(x : Item, y : Item) : Item = y\npublic function bump(mut x : Item) : void {{ x.n += 1 }}\n}}\nextend Array {{\npublic function shorten[T](mut xs : Array[T]) : void {{ let _ := xs.pop() }}\n}}\nlet mut items : Array[Item] := Array.empty()\nitems.append(Item(1))\nlet mut i := Item(4)\n{body}"
        )
    };
    for body in [
        "let o := items[0]\nitems.shorten()\nprint(o.n)",
        "for (o in items) { items.shorten() }",
        "let o := i.same()\ni = Item(5)\nprint(o.n)",
        "let j := Item(6)\nlet o := j.other(i)\ni = Item(5)\nprint(o.n)",
    ] {
        refuses(&extended(body), "E_BORROW_CONFLICT");
    }
    refuses(&extended("print(i.eat())\nprint(i.n)"), "E_USE_AFTER_MOVE");
    refuses(
        &extended("for (k in 0..2) { print(i.eat()) }"),
        "E_USE_AFTER_MOVE",
    );
    refuses(
        &extended("function f(x : Item) : Int = x.eat()"),
        "E_MOVE_BORROWED",
    );
    refuses(&extended("print(items[0].eat())"), "E_MOVE_BORROWED");
    refuses(
        &extended("function f() : Item { let x := Item(1); return x.same() }"),
        "E_BORROW_ESCAPE",
    );
    refuses(
        &extended("scope { spawn items.shorten(); spawn items.shorten() }"),
        "E_TASK_CONFLICT",
    );
    for body in [
        "print(i.eat())\ni = Item(5)\nprint(i.n)",
        "let o := i.twin()\ni = Item(5)\nprint(o.n)",
        "let j := Item(6)\nlet o := i.other(j)\ni = Item(5)\nprint(o.n)",
        "let n := items[0].n\nitems.shorten()\nprint(n)",
        "i.bump()\nprint(i.n)",
        "print(Item(3).eat())",
    ] {
        good(&extended(body));
    }
}

#[test]
fn the_librarys_array_methods_count_as_changes() {
    for change in [
        "items.clear()",
        "let _ := items.remove(0)",
        "items.insert(0, Item(2))",
        "items.reverse()",
        "items.swap(0, 0)",
        "items.sort(key = x => x.n)",
    ] {
        let source = format!(
            "class Item {{\npublic var n : Int\npublic new(n : Int) {{ this.n = n }}\n}}\nlet items : Array[Item] = Array.empty()\nitems.append(Item(1))\nlet o := items[0]\n{change}\nprint(o.n)\n"
        );
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_kestrel"))
            .args(["check", "-"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), source.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();
        let shown =
            String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
        assert!(shown.contains("E_BORROW_CONFLICT"), "{change}: {shown}");
    }
}

#[test]
fn a_lazy_sequence_borrows_the_array_it_reads() {
    let array = |body: &str| {
        format!(
            "class Item {{\npublic var n : Int\npublic new(n : Int) {{ this.n = n }}\n}}\nlet mut items : Array[Item] := Array.empty()\nitems.append(Item(1))\n{body}"
        )
    };
    for body in [
        "let r := items.map(z => z.n)\nitems.append(Item(2))\nprint(r.toList())",
        "let r := items.map(z => z.n)\nitems = Array.empty()\nprint(r.toList())",
        "let r := items.map(z => z.n)\nlet other := items\nprint(r.toList())",
        "let r := items.map(z => z.n).filter(n => n > 0)\nlet _ := items.pop()\nprint(r.toList())",
        "for (z in items.filter(q => q.n > 0)) { let _ := items.pop() }",
        "print([{ let _ := items.pop(); z.n } for z in items])",
    ] {
        refuses(&array(body), "E_BORROW_CONFLICT");
    }
    for body in [
        "let r := items.map(z => z.n).toList()\nitems.append(Item(2))\nprint(r)",
        "for (n in items.map(z => z.n).toList()) { items.append(Item(n)) }",
        "for (n in items.map(z => z.n)) { let _ := items.pop(); break }",
        "let mut xs := [1, 2]\nlet r := xs.map(n => n + 1)\nxs = []\nprint(r.toList())",
    ] {
        good(&array(body));
    }
}

#[test]
fn a_change_that_makes_a_value_comes_before_its_names() {
    let deck = |body: &str| {
        format!(
            "class Item {{\npublic var n : Int\npublic new(n : Int) {{ this.n = n }}\n}}\nclass Deck {{\npublic var items : Array[Item]\npublic new() {{ this.items = Array.empty() }}\npublic mut function draw() : Option[&Item] {{ this.items.append(Item(1)); return this.items.get(0) }}\n}}\nlet deck := Deck()\n{body}"
        )
    };
    good(&deck("if let Some(card) := deck.draw() { print(card.n) }"));
    good(&deck(
        "match deck.draw() { Some(card) => print(card.n), None => {} }",
    ));
    refuses(
        &deck("if let Some(card) := deck.draw() { let _ := deck.draw(); print(card.n) }"),
        "E_BORROW_CONFLICT",
    );
}
