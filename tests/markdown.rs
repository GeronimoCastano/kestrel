//! std.markdown: what each form becomes, that a stranger's text stays harmless, and that a
//! document made to be slow is read in time.
use kestrel::native::TemporaryDirectory;
use std::process::Command;

fn run(source: &str) -> String {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = directory.path().join("main.kes");
    std::fs::write(&file, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Checks the HTML of each source in one program.
fn html(cases: &[(&str, &str)]) {
    let sources = cases
        .iter()
        .map(|(source, _)| serde_json::to_string(source).unwrap())
        .collect::<Vec<_>>()
        .join(", ");
    let text = run(&format!(
        "import std.markdown\nfor (source in [{sources}]) {{ print(markdown.toHtml(source).trim()); print(\"=====\") }}"
    ));
    let shown = text.split("\n=====\n").collect::<Vec<_>>();
    assert_eq!(shown.len(), cases.len() + 1, "{text}");
    for ((source, expected), got) in cases.iter().zip(shown) {
        assert_eq!(got, *expected, "{source:?}");
    }
}

#[test]
fn blocks_become_html() {
    html(&[
        (
            "# One\n\nTwo\n===\n\n### Three ###",
            "<h1>One</h1>\n<h1>Two</h1>\n<h3>Three</h3>",
        ),
        ("first\nsame\n\nsecond", "<p>first\nsame</p>\n<p>second</p>"),
        ("a\\\nb  \nc", "<p>a<br />\nb<br />\nc</p>"),
        ("***\n- - -\n___", "<hr />\n<hr />\n<hr />"),
        (
            "```kestrel now\nlet x := 1 < 2\n\n```",
            "<pre><code class=\"language-kestrel\">let x := 1 &lt; 2\n\n</code></pre>",
        ),
        (
            "    four\n\n      six",
            "<pre><code>four\n\n  six\n</code></pre>",
        ),
        (
            "> one\ntwo\n>\n> > deep",
            "<blockquote>\n<p>one\ntwo</p>\n<blockquote>\n<p>deep</p>\n</blockquote>\n</blockquote>",
        ),
        (
            "- a\n- b\n  - c",
            "<ul>\n<li>a</li>\n<li>b\n<ul>\n<li>c</li>\n</ul>\n</li>\n</ul>",
        ),
        (
            "3. a\n\n4. b",
            "<ol start=\"3\">\n<li>\n<p>a</p>\n</li>\n<li>\n<p>b</p>\n</li>\n</ol>",
        ),
        (
            "- a\n\n\n  b\n- c",
            "<ul>\n<li>\n<p>a</p>\n<p>b</p>\n</li>\n<li>\n<p>c</p>\n</li>\n</ul>",
        ),
        (
            "1. ```\n\t\t\n",
            "<ol>\n<li>\n<pre><code> \t\n</code></pre>\n</li>\n</ol>",
        ),
        ("", ""),
    ]);
}

#[test]
fn text_becomes_html() {
    html(&[
        (
            "*a* _b_ **c** __d__ ***e*** snake_case_name",
            "<p><em>a</em> <em>b</em> <strong>c</strong> <strong>d</strong> <em><strong>e</strong></em> snake_case_name</p>",
        ),
        ("*a **b* c**", "<p><em>a <em><em>b</em> c</em></em></p>"),
        (
            "`a  b` `` c`d `` `*x*`",
            "<p><code>a  b</code> <code>c`d</code> <code>*x*</code></p>",
        ),
        (
            "[a *b*](/u \"t\") [c](<d e>) ![pic *x*](p.png)",
            "<p><a href=\"/u\" title=\"t\">a <em>b</em></a> <a href=\"d%20e\">c</a> <img src=\"p.png\" alt=\"pic x\" /></p>",
        ),
        (
            "[a][Ref] [ref] [no]\n\n[REF]: /there 'T'",
            "<p><a href=\"/there\" title=\"T\">a</a> <a href=\"/there\" title=\"T\">ref</a> [no]</p>",
        ),
        (
            "<https://a.b/c?d=1&e=2> <me@x.org>",
            "<p><a href=\"https://a.b/c?d=1&amp;e=2\">https://a.b/c?d=1&amp;e=2</a> <a href=\"mailto:me@x.org\">me@x.org</a></p>",
        ),
        (
            "\\*a\\* &amp; &copy; &#955; &nope;",
            "<p>*a* &amp; © λ &amp;nope;</p>",
        ),
        (
            "**日本**語 *ß* naïve",
            "<p><strong>日本</strong>語 <em>ß</em> naïve</p>",
        ),
        (
            "a <!-- hidden --> b\n\n<!-- a\nb -->\n\nc",
            "<p>a  b</p>\n<p>c</p>",
        ),
    ]);
}

#[test]
fn the_additions_of_github_work() {
    html(&[
        (
            "| a | b | c |\n|:--|:-:|--:|\n| 1 | `x\\|y` |\n| *2* | 3 | 4 | 5 |",
            "<table>\n<thead>\n<tr>\n<th align=\"left\">a</th>\n<th align=\"center\">b</th>\n<th align=\"right\">c</th>\n</tr>\n</thead>\n<tbody>\n<tr>\n<td align=\"left\">1</td>\n<td align=\"center\"><code>x|y</code></td>\n<td align=\"right\"></td>\n</tr>\n<tr>\n<td align=\"left\"><em>2</em></td>\n<td align=\"center\">3</td>\n<td align=\"right\">4</td>\n</tr>\n</tbody>\n</table>",
        ),
        ("title\n|-|", "<p>title\n|-|</p>"),
        (
            "~~gone~~ ~too~ ~~~",
            "<p><del>gone</del> <del>too</del> ~~~</p>",
        ),
        (
            "see https://a.b/c. (www.x.org)",
            "<p>see <a href=\"https://a.b/c\">https://a.b/c</a>. (<a href=\"http://www.x.org\">www.x.org</a>)</p>",
        ),
    ]);
    let text = run(r#"
import std.markdown.{parse, plainText, Block, Item, Align}
for (block in parse("- [x] bread\n- [ ] milk\n- plain\n\n|a|\n|-:|\n|*b*|\n")) {
    match block {
        Block.Items(start, tight, items) => { print((start, tight, [item.done for item in items].toList())) },
        Block.Table(columns, header, rows) => { print(columns[0] == Align.End); print(plainText(rows[0][0])) },
        _ => {},
    }
}
"#);
    assert_eq!(
        text,
        "(None, true, [Some(true), Some(false), None])\ntrue\nb\n"
    );
}

#[test]
fn a_text_from_a_stranger_stays_harmless() {
    html(&[
        (
            "<script>alert(1)</script>",
            "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>",
        ),
        (
            "<img src=x onerror=alert(1)>",
            "<p>&lt;img src=x onerror=alert(1)&gt;</p>",
        ),
        (
            "[a](javascript:alert(1)) [b](JaVaScRiPt:x) [c](vbscript:x) [d](data:text/html,x)",
            "<p><a href=\"\">a</a> <a href=\"\">b</a> <a href=\"\">c</a> <a href=\"\">d</a></p>",
        ),
        (
            "[a](java&#10;script:x) <javascript:x>",
            "<p><a href=\"\">a</a> <a href=\"\">javascript:x</a></p>",
        ),
        (
            "[a](/x \"\\\"><script>\")",
            "<p><a href=\"/x\" title=\"&quot;&gt;&lt;script&gt;\">a</a></p>",
        ),
        (
            "![\\\"><b>](/x)",
            "<p><img src=\"/x\" alt=\"&quot;&gt;&lt;b&gt;\" /></p>",
        ),
        (
            "```\"><script>\nx\n```",
            "<pre><code class=\"language-&quot;&gt;&lt;script&gt;\">x\n</code></pre>",
        ),
    ]);
}

#[test]
fn a_document_made_to_be_slow_is_read_in_time() {
    let text = run(r#"
import std.markdown
import std.time
let started := time.monotonic()
let texts := [
    "*a _b " * 5000, "**a" * 10000 + "b**" * 10000, "[" * 20000, "[a](" * 10000, "![a" * 10000,
    "[" * 5000 + "a" + "](b)" * 5000, "`a" * 10000, "> " * 5000 + "a", "- " * 5000 + "a",
    "<a" * 10000, "<!--" * 10000, "&a" * 10000, "[a]: /u\n" * 5000, "*a " * 5000 + "a* " * 5000,
    "|a" * 2000 + "\n" + "|-" * 2000 + "\n" + "|\n" * 3000, "\\" * 20000, "a\n" * 20000,
]
for (text in texts) { let _ := markdown.toHtml(text) }
let spent := time.monotonic() - started
print(if spent < 60_000_000_000 then "in time" else f"{spent} ns")
"#);
    assert_eq!(text, "in time\n");
}
