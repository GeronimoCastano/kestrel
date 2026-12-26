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
         JSON at x: \"a\" is not an in-range Int.\n\
         JSON: expected Point, found an array.\n\
         JSON: expected a field name at byte 1.\n\
         JSON: \"12x\" is not an in-range Int.\n\
         JSON: 1e+300 is out of range for Int.\n\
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
        "JSON: Outer is missing field \"name\".\nJSON at inner: Inner is missing field \"x\".\n"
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
            .any(|message| message.contains("parameter named `ignoreUnkown`")),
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
fn snake_case_changes_the_names_of_fields_and_cases_both_ways() {
    let output = stdout(
        r####"import std.json

enum StopReason { EndTurn, WideCircle(double) }
record Usage(inputTokens : Int, outputTokens : Int = 7)
record Reply(
    stopReason : StopReason,
    usage : List[Usage],
    byName : Map[String, Usage],
    shape : StopReason,
    imageURL : Option[String] = None,
    sha256Sum : String = "",
)

let r := Reply(StopReason.EndTurn, [Usage(1)], Map("someKey" => Usage(2)), StopReason.WideCircle(0.5))
let text := json.encode(r, snakeCase = true)
print(text)
let back : Reply := json.decode(text, snakeCase = true)?
print(back == r)

function same[T : json.Codable](value : T, snake : Bool) : T or Error =
    json.decode(json.encode(value, snakeCase = snake), snakeCase = snake)
print(same(r, true)? == r, same(r, false)? == r)

function failure(result : Usage or Error) : String =
    match result { Error(e) => e.message(), usage => usage.text() }
print(failure(json.decode("{\"output_tokens\":1}", snakeCase = true)))
print(failure(json.decode("{\"inputTokens\":1}", snakeCase = true)))
print(failure(json.decode("{\"input_tokens\":1}")))
print(failure(json.decode("{\"input_tokens\":1,\"a_b\":2}", ignoreUnknown = true, snakeCase = true)))
"####,
    );
    assert_eq!(
        output,
        r#"{"stop_reason":"end_turn","usage":[{"input_tokens":1,"output_tokens":7}],"by_name":{"someKey":{"input_tokens":2,"output_tokens":7}},"shape":{"wide_circle":[0.5]},"image_url":null,"sha256_sum":""}
true
true true
JSON: Usage is missing field "input_tokens".
JSON: Usage has no field "inputTokens".
JSON: Usage has no field "input_tokens".
Usage(inputTokens = 1, outputTokens = 7)
"#
    );
}

#[test]
fn snake_case_reads_a_number_that_stands_apart() {
    let output = stdout(
        r####"import std.json

record Now(temperature2m : double, line1 : String = "", pm10 : Option[Int] = None)

let apart : Now := json.decode("{\"temperature_2m\":3.5,\"line_1\":\"a\",\"pm_10\":4}", snakeCase = true)?
print(apart)
let together : Now := json.decode("{\"temperature2m\":3.5,\"line1\":\"a\",\"pm10\":4}", snakeCase = true)?
print(together == apart)
print(json.encode(apart, snakeCase = true))
function read(text : String, snake : Bool) : String {
    let now : Now or Error := json.decode(text, snakeCase = snake)
    match now { Error(e) => e.message(), n => n.text() }
}
print(read("{\"temperature_2m\":3.5}", true))
print(read("{\"temperature_2m\":3.5}", false))
print(read("{\"temperature_2_m\":3.5}", true))
print(read("{}", true))
"####,
    );
    assert_eq!(
        output,
        r#"Now(temperature2m = 3.5, line1 = a, pm10 = Some(4))
true
{"temperature2m":3.5,"line1":"a","pm10":4}
Now(temperature2m = 3.5, line1 = , pm10 = None)
JSON: Now has no field "temperature_2m".
JSON: Now has no field "temperature_2_m".
JSON: Now is missing field "temperature2m".
"#
    );
}

#[test]
fn snake_case_refuses_two_names_that_become_one() {
    let program =
        "import std.json\nrecord P(userId : Int, userID : Int)\nprint(json.encode(P(1, 2)";
    let messages = refuses(&format!("{program}, snakeCase = true))\n"), "E_JSON_TYPE");
    assert!(
        messages
            .iter()
            .any(|message| message.contains("both become `user_id`")),
        "{messages:?}"
    );
    assert_eq!(
        stdout(&format!("{program}))\n")),
        "{\"userId\":1,\"userID\":2}\n"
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

#[test]
fn a_generic_function_reads_and_writes_the_type_its_caller_picks() {
    assert_eq!(
        stdout(
            r#"
import std.json

record Point(x : Int, y : Int = 7)
enum Shape { Dot, Circle(double) }

function read[T : json.Codable](text : String) : T or Error = json.decode(text)
function write[T : json.Codable](value : T) : String = json.encode(value)
function again[T : json.Codable](value : T) : T or Error = read(json.encode(value))
class Shelf[T : json.Codable] {
    var items : List[T] = []
    public mut function load(text : String) : void or Error { this.items = read(text)? }
    public function text() : String = json.encode(this.items)
}

let p : Point or Error := read("{\"x\":1}")
print(write(p?))
print(write(again(Shape.Circle(1.5))?))
let shelf := Shelf[(Int, String)]()
shelf.load("[[1,\"a\"]]")?
print(shelf.text())
"#
        ),
        "{\"x\":1,\"y\":7}\n{\"Circle\":[1.5]}\n[[1,\"a\"]]\n"
    );
}

#[test]
fn codable_refuses_types_without_a_json_form() {
    let bound = "import std.json\nclass Door { public var n : Int = 1; new() {} }\nfunction write[T : json.Codable](value : T) : String = json.encode(value)\n";
    for value in ["Door()", "(n : Int) => n", "[Door()]", "Map(1 => 2)"] {
        refuses(&format!("{bound}print(write({value}))"), "E_TRAIT_BOUND");
    }
    let messages = refuses(
        "import std.json\nfunction read[T](text : String) : T or Error = json.decode(text)",
        "E_JSON_TYPE",
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("[T : json.Codable]")),
        "{messages:#?}"
    );
    refuses(
        "import std.json\nfunction read[T](text : String) : JsonSchema[T] = json.schema()",
        "E_JSON_TYPE",
    );
    refuses("import std.json\nlet s := json.schema()", "E_JSON_TARGET");
}

#[test]
fn a_schema_says_what_decode_accepts() {
    let text = stdout(
        r#"
import std.json

/// Where to look.
record Place(
    /// Its name, such as "Berlin".
    city : String,
    radius : double = 5.0,
    kind : Kind = Kind.Town,
    note : Option[String],
)
/// What sort of place.
enum Kind { Town, Village, Other(String) }
record Tree(name : String, children : List[Tree] = [])
record Mixed(a : (Int, Nat), b : Set[Bool], c : Map[String, Int], d : json.Json)

let place : JsonSchema[Place] := json.schema()
print(place.text)
let tree : JsonSchema[List[Tree]] := json.schema()
print(tree.text)
let mixed : JsonSchema[Mixed] := json.schema()
print(mixed.text)
"#,
    );
    let mut schemas = text
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap());
    assert_eq!(
        schemas.next().unwrap(),
        serde_json::json!({
            "description": "Where to look.",
            "type": "object",
            "properties": {
                "city": {"description": "Its name, such as \"Berlin\".", "type": "string"},
                "radius": {"default": 5.0, "type": "number"},
                "kind": {
                    "description": "What sort of place.",
                    "default": "Town",
                    "anyOf": [
                        {"type": "string", "enum": ["Town", "Village"]},
                        {
                            "type": "object",
                            "properties": {"Other": {
                                "type": "array",
                                "prefixItems": [{"type": "string"}],
                                "minItems": 1,
                                "maxItems": 1
                            }},
                            "required": ["Other"],
                            "additionalProperties": false
                        }
                    ]
                },
                "note": {"anyOf": [{"type": "string"}, {"type": "null"}]}
            },
            "required": ["city"],
            "additionalProperties": false
        })
    );
    let tree = schemas.next().unwrap();
    assert_eq!(tree["items"]["$ref"], "#/$defs/Tree");
    assert_eq!(
        tree["$defs"]["Tree"]["properties"]["children"]["items"]["$ref"],
        "#/$defs/Tree"
    );
    let mixed = schemas.next().unwrap();
    assert_eq!(mixed["properties"]["a"]["prefixItems"][1]["minimum"], 0);
    assert_eq!(mixed["properties"]["b"]["uniqueItems"], true);
    assert_eq!(
        mixed["properties"]["c"]["additionalProperties"]["type"],
        "integer"
    );
    assert_eq!(mixed["properties"]["d"], serde_json::json!({}));
}

/// The schema has the names that `encode` writes with the same option.
#[test]
fn a_schema_has_snake_case_names_on_request() {
    let text = stdout(
        r#"
import std.json
enum StopReason { EndTurn, ToolUse(Call) }
record Call(toolName : String)
record Reply(stopReason : StopReason = StopReason.EndTurn, outputTokens : Int, nextReplies : List[Reply] = [])
let snake : JsonSchema[Reply] := json.schema(snakeCase = true)
print(snake.text)
print(json.encode(Reply(StopReason.EndTurn, 12), snakeCase = true))
function shape[T : json.Codable](_value : T, snakeCase : Bool) : JsonSchema[T] = json.schema(snakeCase = snakeCase)
print(shape(Reply(StopReason.EndTurn, 1), true).text == snake.text)
let plain : JsonSchema[Reply] := json.schema()
print(shape(Reply(StopReason.EndTurn, 1), false).text == plain.text)
print(plain.text.contains("outputTokens") && !plain.text.contains("output_tokens"))
"#,
    );
    let lines = text.lines().collect::<Vec<_>>();
    let schema = serde_json::from_str::<serde_json::Value>(lines[0]).unwrap();
    assert_eq!(schema["required"], serde_json::json!(["output_tokens"]));
    let stop = &schema["properties"]["stop_reason"];
    assert_eq!(stop["default"], "end_turn", "{schema}");
    assert_eq!(stop["anyOf"][0]["enum"], serde_json::json!(["end_turn"]));
    let call = &stop["anyOf"][1]["properties"]["tool_use"]["prefixItems"][0];
    assert_eq!(call["required"], serde_json::json!(["tool_name"]));
    let written = serde_json::from_str::<serde_json::Value>(lines[1]).unwrap();
    for name in written.as_object().unwrap().keys() {
        assert!(schema["properties"].get(name).is_some(), "{name}: {schema}");
    }
    assert_eq!(&lines[2..], ["true"; 3]);
    refuses(
        "import std.json\nrecord User(userId : Int, userID : Int)\nlet s : JsonSchema[User] := json.schema(snakeCase = true)",
        "E_JSON_TYPE",
    );
}

/// Identifiers from other systems often need more digits than a `double` keeps.
#[test]
fn whole_numbers_past_the_exact_range_keep_their_digits() {
    let output = stdout(
        r####"import std.json
record Post(id : Int, serial : Nat, score : double, rest : json.Json)
function show[T : Text](value : T or Error) : void with Effects {
    match value { Error(e) => print(e.message()), v => print(v) }
}
let post : Post or Error := json.decode("{\"id\":9007199254740993,\"serial\":18446744073709551615,\"score\":9007199254740993,\"rest\":[9007199254740993,12]}")
let p := post?
print(f"{p.id} {p.serial} {p.score} {json.stringify(p.rest)}")
for (text in ["-9223372036854775808", "9223372036854775807", "9223372036854775808", "1234567890123456"]) {
    let n : List[Int] or Error := json.decode(f"[{text}]")
    show(n)
}
let d : List[double] or Error := json.decode("[\"9007199254740993\", 1]")
show(d)
let e : List[double] or Error := json.decode("[\"12\"]")
show(e)
"####,
    );
    assert_eq!(
        output,
        "9007199254740993 18446744073709551615 9007199254740992.0 [\"9007199254740993\",12]\n\
         [-9223372036854775808]\n[9223372036854775807]\n\
         JSON at [0]: \"9223372036854775808\" is not an in-range Int.\n[1234567890123456]\n\
         [9007199254740992.0, 1.0]\nJSON at [0]: expected double, found a string.\n"
    );
}

/// Generic code passes on a function that returns nothing. Written out, it is still a mistake.
#[test]
fn void_becomes_null_in_generic_code_only() {
    let output = stdout(
        r#"import std.json
function text[T : json.Codable](run : () -> T with Effects) : String with Effects = json.encode(run())
function through[T : json.Codable](run : () -> T with Effects) : T or Error with Effects =
    json.decode(json.encode(run()))
function shape[T : json.Codable](_run : () -> T with Effects) : String {
    let form : JsonSchema[T] := json.schema()
    form.text
}
function nothing() : void with Effects = print("ran")
print(text(nothing))
print(shape(nothing))
match through(nothing) { Error(e) => print(e.message()), _ => print("back") }
print(through(() => [1, 2])?)
"#,
    );
    assert_eq!(
        output,
        "ran\nnull\n{\"type\":\"null\"}\nran\nback\n[1, 2]\n"
    );
    refuses(
        "import std.json\nprint(json.encode(print(\"x\")))\n",
        "E_JSON_TYPE",
    );
}

#[test]
fn an_error_says_where_the_value_is() {
    let output = stdout(
        r#"import std.json
enum Shape {
    Dot
    Circle(double)
}
record Server(host : String, port : Int)
record Config(
    servers : List[Server] = [],
    limits : Map[String, Int] = Map(),
    shapes : List[Shape] = [],
    at : (Int, Int) = (0, 0),
    next : Option[Config] = None,
)
for (text in [
    "{\"servers\":[{\"host\":\"a\",\"port\":1},{\"host\":\"b\",\"port\":\"no\"}]}",
    "{\"servers\":[{\"host\":\"a\"}]}",
    "{\"limits\":{\"cpu time\":true}}",
    "{\"shapes\":[\"Dot\",{\"Circle\":[\"x\"]}]}",
    "{\"next\":{\"next\":{\"at\":[1,null]}}}",
    "[]",
]) {
    let read : Config or Error := json.decode(text)
    print(match read { Error(e) => e.message(), _ => "ok" })
}
"#,
    );
    assert_eq!(
        output,
        "JSON at servers[1].port: \"no\" is not an in-range Int.\n\
         JSON at servers[0]: Server is missing field \"port\".\n\
         JSON at limits[\"cpu time\"]: expected Int, found a boolean.\n\
         JSON at shapes[1].Circle[0]: expected double, found a string.\n\
         JSON at next.next.at[1]: expected Int, found null.\n\
         JSON: expected Config, found an array.\n"
    );
}

#[test]
fn a_json_value_decodes_and_a_value_becomes_one() {
    let output = stdout(
        r#"import std.json
record Usage(inputTokens : Int, big : Int = 5)
record Event(kind : String, data : json.Json)
let event : Event := json.decode(
    "{\"kind\": \"usage\", \"data\": {\"inputTokens\": 3, \"big\": 9007199254740993}}",
)?
let usage : Usage := json.decode(event.data)?
print(usage)
let refused : Usage or Error := json.decode(event.data, snakeCase = true)
print(match refused { Error(e) => e.message(), _ => "ok" })
let whole := JObject([
    ("usage", json.value(usage, snakeCase = true)),
    ("tags", json.value(["a", "b"])),
    ("best", json.value(Some(3))),
])
print(json.stringify(whole), json.value(event.data) == event.data)
function again[T : json.Codable](value : T) : T or Error = json.decode(json.value(value))
print(again([Usage(1), Usage(2, 3)])?)
"#,
    );
    assert_eq!(
        output,
        "Usage(inputTokens = 3, big = 9007199254740993)\n\
         JSON: Usage has no field \"inputTokens\".\n\
         {\"usage\":{\"input_tokens\":3,\"big\":\"9007199254740993\"},\"tags\":[\"a\",\"b\"],\"best\":3} true\n\
         [Usage(inputTokens = 1, big = 5), Usage(inputTokens = 2, big = 3)]\n"
    );
    refuses(
        "import std.json\nclass C { new() {} }\nprint(json.value(C()))\n",
        "E_JSON_TYPE",
    );
}
