# std.markdown

Markdown text to a tree of blocks, and to HTML.

```kestrel
import std.markdown

print(markdown.toHtml("# Notes\n\nBuy *two* loaves."))
// <h1>Notes</h1>
// <p>Buy <em>two</em> loaves.</p>
```

The module reads [CommonMark](https://commonmark.org) with four additions of GitHub: tables,
task lists, `~~struck~~` text and links without brackets, such as `https://example.com`.

Every text is valid Markdown, so `parse` never gives an Error.

## Text from a stranger

You can show the HTML of a comment that somebody else wrote. HTML in the text is escaped, so a
`<script>` shows as those letters. A link or a picture whose address starts with `javascript:`,
`vbscript:`, `file:` or `data:` loses the address. Pictures inside the text, such as
`data:image/png`, stay. Quotes, lists and emphasis go 100 levels deep; a deeper mark stays text.

A comment in the source, `<!-- like this -->`, is left out.

## Walking through a document

```kestrel
import std.markdown.{parse, plainText, Block}

let titles := [plainText(parts) for (Block.Heading(_, parts)) in parse("# Bread\n\nText\n\n## Rolls")]
print(titles.toList())   // [Bread, Rolls]
```

An app that draws its own text goes over the blocks with `match`:

```kestrel
import std.markdown.{parse, plainText, Block}

for (block in parse("# Bread\n\n- flour\n- water\n")) {
    match block {
        Block.Heading(level, parts) => print(f"{level}: {plainText(parts)}"),
        Block.Items(_, _, items) => print(f"{items.length()} entries"),
        _ => {},
    }
}
```

## Block

A block of a document. `parse` gives them from top to bottom.

| Case | Holds |
|---|---|
| `Heading(level : Int, parts : List[Inline])` | A title. `level` goes from 1 to 6. |
| `Paragraph(parts : List[Inline])` | Text. |
| `CodeBlock(language : String, code : String)` | Code between fences or with four spaces in front. `language` is the first word after the fence, or empty. |
| `Quote(blocks : List[Block])` | Lines that start with `>`. |
| `Items(start : Option[Int], tight : Bool, items : List[Item])` | A list. `start` is the first number, or `None` for a list with dots. A `tight` list has no blank lines between its entries. |
| `Table(columns : List[Align], header : List[List[Inline]], rows : List[List[List[Inline]]])` | A table. Each row has one cell for each column. |
| `Rule` | A line across the page. |

## Item

An entry of a list: `Item(done : Option[Bool], blocks : List[Block])`. For a task, `- [x] bread`,
`done` says whether the box is ticked. Other entries have `None`.

## Inline

A part of a line of text.

| Case | Holds |
|---|---|
| `Text(value : String)` | Plain text. A line break in the source stays `\n`. |
| `Code(value : String)` | Text between backticks. |
| `Emphasis(parts : List[Inline])` | `*text*` or `_text_`. |
| `Strong(parts : List[Inline])` | `**text**` or `__text__`. |
| `Strike(parts : List[Inline])` | `~~text~~`. |
| `Link(url : String, title : String, parts : List[Inline])` | A link. `title` may be empty. |
| `Image(url : String, title : String, alt : String)` | A picture and the words for a reader who cannot see it. |
| `Break` | A line break from two spaces or a backslash at the end of a line. |

## Align

How a column of a table is aligned: `Start`, `Center`, `End`, or `Default` when the source does not say.

## Functions

### `parse(text : String) : List[Block]`

Reads a document.

| Argument | Meaning |
|---|---|
| `text : String` | The Markdown source. |

### `toHtml(text : String) : String`

The document as HTML, for a web page or an e-mail.

| Argument | Meaning |
|---|---|
| `text : String` | The Markdown source. |

### `toHtml(blocks : List[Block]) : String`

The HTML of blocks that `parse` gave, perhaps after a change.

| Argument | Meaning |
|---|---|
| `blocks : List[Block]` | The blocks. |

### `plainText(parts : List[Inline]) : String`

The words without their form, for a title or a search.

| Argument | Meaning |
|---|---|
| `parts : List[Inline]` | The parts of a heading, a paragraph or a cell. |
