//! std.xml: what it reads, what it refuses with a line, and that writing gives the same tree back.
use kestrel::{
    core,
    modules::check_path,
    native::{self, TemporaryDirectory},
};
use std::process::Command;

/// What the program prints, one line for each case.
fn lines(source: &str) -> Vec<String> {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("test.kes");
    std::fs::write(&file, format!("import std.xml\n{source}")).unwrap();
    let project = check_path(&file, dir.path()).unwrap();
    assert!(project.is_ok(), "{}", project.render_diagnostics());
    let program = core::lower(&project).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let binary = dir.path().join("program");
    native::build(&program, &binary).unwrap();
    let output = Command::new(&binary).output().unwrap();
    let text = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
    assert!(output.status.success(), "{text}");
    text.lines().map(str::to_owned).collect()
}

const FEED: &str = r##"
let feed := xml.parse("""
    <?xml version="1.0" encoding="UTF-8"?>
    <!-- made by hand -->
    <!DOCTYPE rss [ <!ENTITY a "]>"> <!-- ' --> <!ELEMENT b (c)> ]>
    <rss version="2.0" xmlns:m='urn:m'>
      <channel>
        <title> News &amp; more </title>
        <item id="a'b"><title>One</title><m:text><![CDATA[<p>x & y</p>]]></m:text><empty/></item>
        <item id = 'c&quot;d
    e' ><title>T<b>w</b>o &#233;&#xE9;</title ><?skip me?></item>
      </channel>
    </rss>
    <!-- the end -->
    """)?
let channel := feed.child("channel") ?? feed
"##;

#[test]
fn a_feed_becomes_a_tree() {
    let found = lines(&format!(
        r#"{FEED}
print(feed.name, feed.attribute("version"), feed.attribute("xmlns:m"), feed.attribute("none"))
print(channel.textOf("title"), channel.textOf("none"), feed.child("item").isNone())
print([item.textOf("title") for item in feed.all("item")])
print([item.attribute("id") for item in channel.children("item")])
print(channel.children().map(e => e.name).toList(), channel.children("item")[0].children().length())
print(feed.all("m:text")[0].content(), feed.all("empty")[0].nodes.length(), feed.all("b")[0].content())
let words := xml.parse("<p>A <b>bold</b>\r\nword</p>")?
print(words.nodes, words.content().debug())
print(xml.parse("<p>a<!-- x -->b<![CDATA[ & c]]><![CDATA[]]><i/>d</p>")?.nodes)
"#
    ));
    assert_eq!(
        found,
        [
            "rss Some(2.0) Some(urn:m) None",
            "Some(News & more) None true",
            "[Some(One), Some(Two éé)]",
            "[Some(a'b), Some(c\"d e)]",
            "[title, item, item] 3",
            "<p>x & y</p> 0 w",
            "[Text(value = A ), Child(element = Element(name = b, attributes = Map(), nodes = [Text(value = bold)])), Text(value = \nword)] \"A bold\\nword\"",
            "[Text(value = ab & c), Child(element = Element(name = i, attributes = Map(), nodes = [])), Text(value = d)]",
        ]
        .join("\n")
        .lines()
        .collect::<Vec<_>>()
    );
}

#[test]
fn what_is_no_xml_gets_a_line_and_a_reason() {
    let cases = [
        ("", "the text has no element"),
        ("words", "expected `<`"),
        ("<a>", "`<a>` is never closed"),
        ("<a></b>", "expected `</a>`, found `</b>`"),
        ("<a", "expected `>` at the end of `<a`"),
        ("<a></a", "expected `>` after `</a`"),
        ("</a>", "expected an element"),
        ("<![CDATA[x]]>", "expected an element"),
        ("<", "expected an element"),
        ("<a><1/></a>", "expected a name"),
        ("<a x/>", "the attribute `x` has no value"),
        ("<a x=1/>", "the value of `x` needs quotes"),
        ("<a x='1/>", "the value of `x` is never closed"),
        ("<a x='1' x='2'/>", "the attribute `x` stands twice"),
        (
            "<a x='1'y='2'/>",
            "expected a space before the next attribute",
        ),
        ("<a x='<'/>", "write `&lt;` for a `<` inside an attribute"),
        ("<a>b & c</a>", "write `&amp;` for a `&` in the text"),
        ("<a>&nbsp;</a>", "`&nbsp;` is no character of XML"),
        ("<a>&#0;</a>", "`&#0;` is no character of XML"),
        ("<a>&#xD800;</a>", "`&#xD800;` is no character of XML"),
        ("<a>&#x;</a>", "`&#x;` is no character of XML"),
        ("<a>&#1f;</a>", "`&#1f;` is no character of XML"),
        (
            "<a>&#99999999999999999999;</a>",
            "`&#99999999999999999999;` is no character of XML",
        ),
        ("<a>\\u{1}</a>", "XML has no control characters"),
        ("<a/><b/>", "something follows the end of `a`"),
        ("<a><!-- b</a>", "a comment is never closed"),
        ("<a><![CDATA[b</a>", "a CDATA section is never closed"),
        ("<?xml <a/>", "an instruction is never closed"),
        ("<!DOCTYPE a [ <a/>", "the document type is never closed"),
    ];
    let list: Vec<_> = cases.iter().map(|(text, _)| format!("{text:?}")).collect();
    let list = list.join(", ").replace("\\\\u", "\\u");
    let found = lines(&format!(
        "for (text in [{list}]) {{ print(match xml.parse(\"\\n\" + text) {{ Error(e) => e.message(), _ => \"fine\" }}) }}"
    ));
    for ((text, reason), found) in cases.iter().zip(&found) {
        assert_eq!(found, &format!("XML line 2: {reason}."), "{text}");
    }
    assert_eq!(found.len(), cases.len());
}

/// Texts that are made to use up the memory or the stack of the reader.
#[test]
fn a_hostile_document_costs_nothing() {
    let found = lines(
        r#"
let deep := xml.parse("<a>" * 300000)
print(match deep { Error(e) => e.message(), _ => "fine" })
let fits := xml.parse("<a>" * 256 + "</a>" * 256)?
print(fits.all("a").length(), xml.write(fits, indent = 1).length() > 256)
let bomb := "<!DOCTYPE a [<!ENTITY b \"boom\"><!ENTITY c \"&b;&b;\">]><a>&c;</a>"
print(match xml.parse(bomb) { Error(e) => e.message(), _ => "fine" })
let file := "<!DOCTYPE a [<!ENTITY b SYSTEM \"file:///etc/hosts\">]><a>&b;</a>"
print(match xml.parse(file) { Error(e) => e.message(), _ => "fine" })
"#,
    );
    assert_eq!(
        found,
        [
            "XML line 1: elements nest too deeply.",
            "255 true",
            "XML line 1: `&c;` is no character of XML.",
            "XML line 1: `&b;` is no character of XML.",
        ]
    );
}

#[test]
fn a_written_tree_reads_back_the_same() {
    let found = lines(&format!(
        r#"{FEED}
print(xml.parse(xml.write(feed))? == feed)
let hard := "a<b>&\"c'd]]>\r\n\te é"
let page := xml.element("list", [xml.element("one", hard, Map("x" => hard)), xml.Element("two")], Map("n" => "1"))
print(xml.parse(xml.write(page))? == page, xml.parse(xml.write(page, indent = 4))?.child("one") == page.child("one"))
print(xml.write(xml.element("a", [xml.element("b", "x & y"), xml.Element("c")]), indent = 2))
print(xml.write(xml.parse("<p>A <b>bold</b> word</p>")?, indent = 2))
print(xml.write(xml.element("a", "x\u{{1}}y")).debug())
"#
    ));
    assert_eq!(
        found,
        [
            "true",
            "true true",
            "<a>",
            "  <b>x &amp; y</b>",
            "  <c/>",
            "</a>",
            "<p>A <b>bold</b> word</p>",
            "\"<a>x\u{FFFD}y</a>\"",
        ]
    );
}

/// Marks next to letters of several bytes, in thousands of orders. None may stop the program.
#[test]
fn any_text_gives_a_tree_or_an_error() {
    let found = lines(
        r##"
import std.random.{Rng}
let bits := ["<", ">", "</", "/>", "<!--", "-->", "<![CDATA[", "]]>", "<?", "?>", "<!DOCTYPE", "&", "&amp;", "&#233;", ";", "\"", "=",
    " ", "\r\n", "é", "漢", "🎉", "\u{FEFF}", "b", "x=", "<b>", "</b>", "<b", "<é", "</é"]
let mut rng := Rng.seeded(7)
let mut (trees, lost) := (0, 0)
for (_ in 0..20000) {
    let text := "<b>" + [bits[rng.integers(0, bits.length())] for _ in 0..rng.integers(0, 9)].join("") + "</b>"
    match xml.parse(text) {
        Error(_) => {},
        tree => {
            trees += 1
            if xml.parse(xml.write(tree))? != tree { lost += 1 }
        },
    }
}
print(trees > 1000, lost)
"##,
    );
    assert_eq!(found, ["true 0"]);
}

#[test]
fn a_second_project_in_the_same_process_finds_the_same_methods() {
    // The checks of std.xml are kept from the first folder.
    for inside in ["<b/>", "<c/>"] {
        let shown = lines(&format!(
            "for (e in xml.parse(\"<a>{inside}</a>\")?.children()) {{ print(e.name) }}"
        ));
        assert_eq!(shown, [&inside[1..2]]);
    }
}
