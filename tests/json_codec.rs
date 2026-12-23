//! std.json's type-directed codec: `json.encode` writes a value's JSON form from
//! its static type, and `json.decode` reads one from the expected type.
use kestrel::{modules::check_source, native::TemporaryDirectory};
use std::process::{Command, Output};

fn run(source: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg("main.kes")
        .current_dir(directory.path())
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

fn refuses(source: &str, code: &str) -> Vec<String> {
    let checked = check_source("json_codec.kes", source);
    assert!(
        checked
            .checked
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == code),
        "Expected {code} in:\n{source}\n{:#?}",
        checked.checked.diagnostics
    );
    checked
        .checked
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect()
}

#[test]
fn a_record_of_primitives_round_trips() {
    let output = stdout(
        r####"import std.json

record Point(x : Int, y : Int, label : String, ratio : double, visible : Bool)

let p := Point(1, -2, "hi", 2.5, true)
let text := json.encode(p)
print(text)
let decoded : Point or Error := json.decode(text)
let q := decoded?
print(q.x)
print(q.y)
print(q.label)
print(q.ratio)
print(q.visible)
"####,
    );
    assert_eq!(
        output,
        "{\"x\":1,\"y\":-2,\"label\":\"hi\",\"ratio\":2.5,\"visible\":true}\n\
         1\n-2\nhi\n2.5\ntrue\n"
    );
}

#[test]
fn a_record_with_a_list_and_an_option_round_trips() {
    let output = stdout(
        r####"import std.json

record Shape(name : String, tags : List[String], label : Option[String])

let shape := Shape("box", ["a", "b"], Some("big"))
let text := json.encode(shape)
print(text)
let decoded : Shape or Error := json.decode(text)
let back := decoded?
print(back.name)
print(back.tags.length())
print(match back.label { Some(value) => value, None => "none" })

let bare := Shape("plain", [], None)
print(json.encode(bare))
let decodedBare : Shape or Error := json.decode(json.encode(bare))
print(match (decodedBare?).label { Some(value) => value, None => "none" })
"####,
    );
    assert_eq!(
        output,
        "{\"name\":\"box\",\"tags\":[\"a\",\"b\"],\"label\":\"big\"}\n\
         box\n2\nbig\n\
         {\"name\":\"plain\",\"tags\":[],\"label\":null}\n\
         none\n"
    );
}

#[test]
fn a_record_inside_a_record_round_trips() {
    let output = stdout(
        r####"import std.json

record Point(x : Int, y : Int)
record Segment(from : Point, to : Point, weight : double)

let segment := Segment(Point(1, 2), Point(3, 4), 0.5)
let text := json.encode(segment)
print(text)
let decoded : Segment or Error := json.decode(text)
let back := decoded?
print(back.from.x)
print(back.to.y)
print(back.weight)
"####,
    );
    assert_eq!(
        output,
        "{\"from\":{\"x\":1,\"y\":2},\"to\":{\"x\":3,\"y\":4},\"weight\":0.5}\n\
         1\n4\n0.5\n"
    );
}

#[test]
fn an_enum_round_trips_with_and_without_payloads() {
    let output = stdout(
        r####"import std.json

enum Color { Red, Green, Rgb(Int, Int, Int) }

print(json.encode(Color.Red))
print(json.encode(Color.Rgb(1, 2, 3)))

let red : Color or Error := json.decode("\"Red\"")
print(match red? { Red => "red", Green => "green", Rgb(r, g, b) => "rgb" })

let rgb : Color or Error := json.decode("{\"Rgb\": [4, 5, 6]}")
print(match rgb? { Red => "red", Green => "green", Rgb(r, g, b) => f"{r + g + b}" })
"####,
    );
    assert_eq!(output, "\"Red\"\n{\"Rgb\":[1,2,3]}\nred\n15\n");
}

#[test]
fn a_map_a_set_and_a_tuple_round_trip() {
    let output = stdout(
        r####"import std.json

let m : Map[String, Int] = Map("a" => 1, "b" => 2)
let mapText := json.encode(m)
print(mapText.startsWith("{"))
let mapBack : Map[String, Int] or Error := json.decode(mapText)
print((mapBack?).length())

let s : Set[String] = Set("x", "y", "z")
let setText := json.encode(s)
print(setText.startsWith("["))
let setBack : Set[String] or Error := json.decode(setText)
let values := setBack?
print(values.length())
print(values.contains("y"))

let t := (1, "two", true)
print(json.encode(t))
let tupleBack : (Int, String, Bool) or Error := json.decode(json.encode(t))
let (a, b, c) := tupleBack?
print(a)
print(b)
print(c)
"####,
    );
    assert_eq!(
        output,
        "true\n2\ntrue\n3\ntrue\n[1,\"two\",true]\n1\ntwo\ntrue\n"
    );
}

#[test]
fn the_int_limit_is_a_number_up_to_the_exact_double_range() {
    let output = stdout(
        r####"import std.json

let top : Int or Error := json.decode("9007199254740991")
let inner : Int := top?
print(inner)
let roundTrip : Int or Error := json.decode(json.encode(inner))
print(roundTrip?)

print(json.encode(9007199254740992))
print(json.encode(-9007199254740992))
let number : Int or Error := json.decode("9007199254740992")
print(number?)
let text : Int or Error := json.decode("\"9007199254740992\"")
print(text?)
let negative : Int or Error := json.decode("\"-9007199254740992\"")
print(negative?)
"####,
    );
    assert_eq!(
        output,
        "9007199254740991\n9007199254740991\n\
         \"9007199254740992\"\n\"-9007199254740992\"\n\
         9007199254740992\n9007199254740992\n-9007199254740992\n"
    );
}

#[test]
fn every_decode_error_says_what_was_wrong() {
    let output = stdout(
        r####"import std.json

record Point(x : Int, y : Int)
enum Color { Red, Rgb(Int, Int, Int) }

function pointError(result : Point or Error) : String =
    match result { RuntimeError.Message(message) => message, _ => "no error" }
function intError(result : Int or Error) : String =
    match result { RuntimeError.Message(message) => message, _ => "no error" }
function natError(result : Nat or Error) : String =
    match result { RuntimeError.Message(message) => message, _ => "no error" }
function colorError(result : Color or Error) : String =
    match result { RuntimeError.Message(message) => message, _ => "no error" }
function tupleError(result : (Int, Int) or Error) : String =
    match result { RuntimeError.Message(message) => message, _ => "no error" }
function boolError(result : Bool or Error) : String =
    match result { RuntimeError.Message(message) => message, _ => "no error" }

print(pointError(json.decode("{\"x\": 1}")))
print(pointError(json.decode("{\"x\": 1, \"y\": 2, \"z\": 3}")))
print(pointError(json.decode("{\"x\": \"a\", \"y\": 2}")))
print(pointError(json.decode("[1, 2]")))
print(pointError(json.decode("{")))
print(intError(json.decode("\"12x\"")))
print(intError(json.decode("1e300")))
print(intError(json.decode("1.5")))
print(natError(json.decode("-1")))
print(natError(json.decode("\"18446744073709551616\"")))
print(colorError(json.decode("\"Blue\"")))
print(colorError(json.decode("{\"Rgb\": [1, 2]}")))
print(colorError(json.decode("{\"Rgb\": 5}")))
print(colorError(json.decode("{\"Rgb\": [1, 2, 3], \"Red\": []}")))
print(tupleError(json.decode("[1]")))
print(boolError(json.decode("\"true\"")))
print(boolError(json.decode("1 2")))
"####,
    );
    assert_eq!(
        output,
        "JSON: Point is missing field \"y\".\n\
         JSON: Point has no field \"z\".\n\
         JSON: \"a\" is not an in-range Int.\n\
         JSON: expected Point, found an array.\n\
         JSON: expected a field name at byte 1.\n\
         JSON: \"12x\" is not an in-range Int.\n\
         JSON: 1.0000000000000001e+300 is out of range for Int.\n\
         JSON: 1.5 is out of range for Int.\n\
         JSON: -1.0 is out of range for Nat.\n\
         JSON: \"18446744073709551616\" is not an in-range Nat.\n\
         JSON: \"Blue\" is not a case of Color.\n\
         JSON: case \"Rgb\" of Color takes 3 payloads.\n\
         JSON: case \"Rgb\" of Color needs an array of payloads.\n\
         JSON: a case of Color is an object with one key.\n\
         JSON: (Int, Int) takes 2 items.\n\
         JSON: expected Bool, found a string.\n\
         JSON: text after the value at byte 2.\n"
    );
}

#[test]
fn a_class_is_refused_with_e_json_type() {
    let messages = refuses(
        r####"import std.json
class Counter {
    public var count : Int
    new() { this.count = 0 }
}
print(json.encode(Counter()))
"####,
        "E_JSON_TYPE",
    );
    assert!(
        messages
            .iter()
            .any(|message| message == "json.encode does not support the class `Counter`."),
        "{messages:?}"
    );
}

#[test]
fn a_function_value_is_refused_with_e_json_type() {
    let messages = refuses(
        r####"import std.json
function double(value : Int) : Int = value * 2
print(json.encode(double))
"####,
        "E_JSON_TYPE",
    );
    assert!(
        messages
            .iter()
            .any(|message| message == "json.encode does not support a function value."),
        "{messages:?}"
    );
}

#[test]
fn a_map_with_non_string_keys_is_refused() {
    let messages = refuses(
        r####"import std.json
let m : Map[Int, String] = Map(1 => "a")
print(json.encode(m))
"####,
        "E_JSON_TYPE",
    );
    assert!(
        messages.iter().any(|message| message
            == "json.encode does not support `Map[Int, String]`, because a Map becomes an object only with String keys."),
        "{messages:?}"
    );
}

#[test]
fn a_missing_target_type_is_reported() {
    refuses(
        r####"import std.json
let value := json.decode("1")
print(value)
"####,
        "E_JSON_TARGET",
    );
}

#[test]
fn the_codec_must_be_called_directly() {
    refuses(
        r####"import std.json
let codec := json.encode
print(codec)
"####,
        "E_JSON_CALL",
    );
}

#[test]
fn a_nat_round_trips_through_its_string_form() {
    let output = stdout(
        r####"import std.json

let big : Nat or Error := json.decode("\"18446744073709551615\"")
let value := big?
print(value)
print(json.encode(value))
let small : Nat or Error := json.decode("42")
print(small?)
"####,
    );
    assert_eq!(
        output,
        "18446744073709551615\n\"18446744073709551615\"\n42\n"
    );
}

#[test]
fn an_absent_field_takes_its_default_and_an_absent_option_is_none() {
    let output = stdout(
        r####"import std.json

record Inner(x : Int, label : String = "none")
record Outer(name : String, count : Int = 5, note : Option[String], inner : Inner, tags : List[Inner] = [])

let decoded : Outer or Error := json.decode("{\"name\":\"a\",\"inner\":{\"x\":1}}")
let o := decoded?
print(o.name)
print(o.count)
print(o.note)
print(o.inner.label)
print(o.tags.length())
"####,
    );
    assert_eq!(output, "a\n5\nNone\nnone\n0\n");
}

#[test]
fn a_present_value_and_a_null_option_win_over_the_defaults() {
    let output = stdout(
        r####"import std.json

record Inner(x : Int, label : String = "none")
record Outer(name : String, count : Int = 5, note : Option[String], inner : Inner, tags : List[Inner] = [])

let text := "{\"name\":\"b\",\"count\":7,\"note\":null,\"inner\":{\"x\":2,\"label\":\"L\"},\"tags\":[{\"x\":3}]}"
let decoded : Outer or Error := json.decode(text)
let o := decoded?
print(o.name)
print(o.count)
print(o.note)
print(o.inner.label)
print(o.tags.length())
"####,
    );
    assert_eq!(output, "b\n7\nNone\nL\n1\n");
}

#[test]
fn ignore_unknown_skips_unknown_keys_at_every_level() {
    let output = stdout(
        r####"import std.json

record Inner(x : Int, label : String = "none")
record Outer(name : String, inner : Inner, tags : List[Inner])

let text := "{\"name\":\"c\",\"extra\":1,\"inner\":{\"x\":4,\"q\":[1,2]},\"tags\":[{\"x\":5,\"z\":true}]}"
let decoded : Outer or Error := json.decode(text, ignoreUnknown = true)
let o := decoded?
print(o.name)
print(o.inner.x)
print(o.inner.label)
print(o.tags.length())
"####,
    );
    assert_eq!(output, "c\n4\nnone\n1\n");
}

#[test]
fn ignore_unknown_can_be_a_variable_or_a_positional_argument() {
    let output = stdout(
        r####"import std.json

record Outer(name : String)

function failure(result : Outer or Error) : String =
    match result { RuntimeError.Message(message) => message, _ => "no error" }

let text := "{\"name\":\"d\",\"junk\":1}"
let flag := true
print(failure(json.decode(text, flag)))
print(failure(json.decode(text, true)))
print(failure(json.decode(text, false)))
print(failure(json.decode(text)))
"####,
    );
    assert_eq!(
        output,
        "no error\nno error\nJSON: Outer has no field \"junk\".\nJSON: Outer has no field \"junk\".\n"
    );
}

#[test]
fn a_missing_field_without_a_default_is_still_an_error_that_names_it() {
    let output = stdout(
        r####"import std.json

record Inner(x : Int)
record Outer(name : String, inner : Inner)

function failure(result : Outer or Error) : String =
    match result { RuntimeError.Message(message) => message, _ => "no error" }

print(failure(json.decode("{\"inner\":{\"x\":1}}")))
print(failure(json.decode("{\"name\":\"e\",\"inner\":{}}")))
"####,
    );
    assert_eq!(
        output,
        "JSON: Outer is missing field \"name\".\nJSON: Inner is missing field \"x\".\n"
    );
}

#[test]
fn an_unknown_argument_name_or_a_non_bool_flag_is_refused() {
    let typo = refuses(
        "import std.json\nrecord P(x : Int)\nlet a : P or Error := json.decode(\"{\\\"x\\\":1}\", ignoreUnkown = true)\n",
        "E_CALL_ARGUMENTS",
    );
    assert!(
        typo.iter()
            .any(|message| message.contains("parameter named `ignoreUnkown`")
                && message.contains("ignoreUnknown : Bool")),
        "{typo:?}"
    );
    let mistyped = refuses(
        "import std.json\nrecord P(x : Int)\nlet b : P or Error := json.decode(\"{\\\"x\\\":1}\", ignoreUnknown = 1)\n",
        "E_CALL_ARGUMENTS",
    );
    assert!(
        mistyped
            .iter()
            .any(|message| message.contains("expects type `Bool`")),
        "{mistyped:?}"
    );
}

#[test]
fn a_json_field_keeps_whatever_the_text_holds() {
    let output = stdout(
        r####"import std.json
record Event(kind : String, data : json.Json, extra : Option[json.Json], many : List[json.Json])
let text := "{\"kind\":\"a\",\"data\":{\"q\":[1,null]},\"many\":[1,\"b\",{\"c\":true}]}"
let decoded : Event or Error := json.decode(text)
let event := decoded?
print(event.data)
print(json.encode(event))
let whole : json.Json or Error := json.decode("[1]")
print(json.encode(whole?))
"####,
    );
    assert_eq!(
        output,
        "JObject([(q, JArray([JNumber(1.0), JNull]))])\n{\"kind\":\"a\",\"data\":{\"q\":[1,null]},\"extra\":null,\"many\":[1,\"b\",{\"c\":true}]}\n[1]\n"
    );
}
