# std.xml

XML text to a tree of elements, and back. Feeds, site maps, office files and many web services use it.

```kestrel
import std.xml

let feed := xml.parse("""
    <rss><channel>
        <title>Bird news</title>
        <item><title>A kestrel &amp; her nest</title><link>https://birds.example/1</link></item>
        <item><title>First swift</title></item>
    </channel></rss>
    """)?

for (item in feed.all("item")) {
    print(item.textOf("title") ?? "Untitled", item.textOf("link"))
}
// A kestrel & her nest Some(https://birds.example/1)
// First swift None
```

## The types

```kestrel
public record Element(name : String, attributes : Map[String, String] = Map(), nodes : List[Node] = [])

public enum Node {
    Child(element : Element)
    Text(value : String)
}
```

`nodes` holds what stands inside an element, in the order of the text. Most programs need only the methods
below. `nodes` is for text with elements in it, such as `<p>A <b>bold</b> word</p>`.

| Method of `Element` | Gives |
|---|---|
| `attribute(name)` | The value of an attribute, as `Option`. |
| `child(name)` | The first element with this name directly inside, as `Option`. |
| `children()`, `children(name)` | The elements directly inside, all of them or those with this name. |
| `all(name)` | Every element with this name at any depth, in the order of the text. |
| `content()` | The text inside, that of inner elements too, without the space around it. |
| `textOf(name)` | The `content()` of `child(name)`, as `Option`. |

## Functions

### `parse(text : String) : Element or Error`

Reads a document and gives its root element.

| Argument | Meaning |
|---|---|
| `text : String` | The document. |

An error says what is wrong and in which line:

```text
XML line 3: expected `</title>`, found `</item>`.
```

### `write(element : Element, indent : Int = 0) : String`

Writes an element and all it holds.

| Argument | Meaning |
|---|---|
| `element : Element` | The root of the document. |
| `indent : Int` | Spaces for each level. Elements that hold only elements get a line each. `0` adds no space. |

Characters with a meaning in XML are escaped, so a text from a stranger stays a text. Names are written as they are.
XML has no control characters, so each one becomes `\u{FFFD}`.
Start a file with `<?xml version="1.0" encoding="UTF-8"?>` when its reader asks for it.

### `element(name : String, text : String, attributes : Map[String, String] = Map()) : Element`

An element that holds a text.

### `element(name : String, children : List[Element], attributes : Map[String, String] = Map()) : Element`

An element that holds other elements.

```kestrel
let map := xml.element("urlset", [
    xml.element("url", [xml.element("loc", "https://birds.example/?page=1&size=20")]),
], Map("xmlns" => "http://www.sitemaps.org/schemas/sitemap/0.9"))

print(xml.write(map, indent = 2))
```

```text
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
  <url>
    <loc>https://birds.example/?page=1&amp;size=20</loc>
  </url>
</urlset>
```

## Notes

- A name keeps its prefix, so ask for `all("media:thumbnail")` or `textOf("content:encoded")`.
- `parse` skips comments, instructions and the document type. A text that a comment or a CDATA section splits is one
  `Text`. It never reads the entities that a document type
  declares, since they can name files of the computer or grow a small text to gigabytes. A text that uses one is
  an error.
- Elements nest 256 deep at most.
- HTML is not XML: `<br>` has no end there. Text with HTML in it, as in the description of a feed, arrives as text.
  `markdown.fromHtml` of [std.markdown](markdown.md) reads it.
- The text is a `String`, and so UTF-8. An `encoding` in the first line changes nothing.
