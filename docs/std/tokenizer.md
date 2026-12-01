# std.tokenizer

A byte-pair tokenizer. It learns a vocabulary from a text, turns text into token
IDs, and turns the IDs back into the same text.

```kestrel
import std.tokenizer

let model := Tokenizer.train("the cat sat on the mat", 300)
print(model.vocabularySize())                    // 258
print(model.decode(model.encode("the cat")))     // the cat
```

## The model

Byte-pair encoding starts with one token per byte: IDs 0 to 255, plus an
end-of-word marker at 256. Words are the runs between whitespace, and a run of
whitespace is a chunk of its own. The marker closes a word and takes no part in
a merge, so a merge never crosses a word boundary.

Training counts every adjacent pair inside a chunk, merges the most frequent
pair whose count is above `minimumFrequency`, and repeats. Each merge adds one
token whose bytes are the two tokens side by side. A tie goes to the pair with
the smaller numeric order, so the same text and arguments always produce the
same vocabulary.

The units are bytes, not characters, so a token can end in the middle of a
multi-byte character. Keeping bytes is what makes the round trip exact for any
UTF-8 text.

## Training

### `Tokenizer.train(text : String, vocabularySize : Int, minimumFrequency : Int = 2) : Tokenizer`

| Argument | Meaning |
|---|---|
| `text : String` | The corpus to learn from. |
| `vocabularySize : Int` | The largest vocabulary to build, counting the 257 starting tokens. |
| `minimumFrequency : Int` | How often a pair must appear before it merges. A pair must appear more than this many times. |

The vocabulary starts at 257 tokens. It grows to `vocabularySize` when the text
holds enough pairs above the threshold; otherwise training stops smaller. A size
below 257 gives the 257 starting tokens.

```kestrel
let model := Tokenizer.train("ab ab ab xy", 300)
print(model.vocabularySize())        // 258
print(model.encode("ab").length())   // 1
print(model.encode("xy").length())   // 2
```

The pair of bytes `a` and `b` appears three times, above the default threshold
of 2, so it merges. `x` and `y` appear once and stay apart. Training stops at
258 because no other pair appears more than twice.

With $N$ bytes of text and a vocabulary of $V$ tokens, training takes
$O(N \log N)$ time and $O(N)$ memory. Pair counts are updated as merges happen,
so a merge visits only the positions where its pair occurs, not the whole token
list.

## Encoding and decoding

### `encode(text : String) : List[Int]`

The token IDs of `text`. End-of-word markers are left out, so `decode` gives the
text back.

| Argument | Meaning |
|---|---|
| `text : String` | The text to encode. |

```kestrel
let model := Tokenizer.train("the cat sat on the mat", 300)
let ids := model.encode("the cat")
print(ids)                   // [116, 104, 101, 32, 99, 257]
print(model.decode(ids))     // the cat
```

Encoding scans the text once per merge round, so it takes $O(nV)$ time in the
worst case for $n$ bytes and a vocabulary of $V$ tokens. Most text needs far
fewer rounds.

### `decode(ids : List[Int]) : String`

The text the IDs stand for. Use IDs from the same tokenizer; an ID outside the
vocabulary stops the program with a range error.

| Argument | Meaning |
|---|---|
| `ids : List[Int]` | The token IDs. |

### `vocabularySize() : Int`

The number of tokens, including the byte tokens and the end-of-word marker.

### `tokenText(id : Int) : String`

The bytes of one token as text. A byte token that is not valid UTF-8 on its own
comes out as `\xNN` escapes, and the end-of-word marker comes out as `<eow>`.

| Argument | Meaning |
|---|---|
| `id : Int` | The token ID. |

```kestrel
print(model.tokenText(65))    // A
print(model.tokenText(233))   // \xe9
print(model.tokenText(256))   // <eow>
```

## Saving and loading

### `save(path : String) : void or Error with Effects`

Writes the vocabulary as JSON. The directory must exist.

| Argument | Meaning |
|---|---|
| `path : String` | The file to write. |

### `Tokenizer.load(path : String) : Tokenizer or Error with Effects`

Reads a vocabulary written by `save`. A missing field, another format version,
or a token that does not match its merge returns an error.

| Argument | Meaning |
|---|---|
| `path : String` | The file to read. |

```kestrel
model.save("model.json")?
let loaded := Tokenizer.load("model.json")?
print(loaded.encode("the cat") == model.encode("the cat"))   // true
```

## The saved file

`save` writes one JSON object with three fields:

| Field | Holds |
|---|---|
| `format` | The format version, currently 1. A file with another version is refused. |
| `tokens` | One array of byte values per token, in ID order. |
| `merges` | One pair of token IDs per merged token, in merge order. |

The first 257 entries of `tokens` are the 256 byte tokens and the empty
end-of-word marker. Token 257 is the merge of `merges[0]`, token 258 the merge
of `merges[1]`, and so on.

`load` checks each token against the merge that made it, so a hand-edited file
either loads or reports the first inconsistency.

## Notes

- `decode(encode(text)) == text` for every valid UTF-8 string, including the
  empty string, accented text and emoji.
- Training is deterministic: the same text and arguments produce the same
  vocabulary.
- A merge never crosses a word boundary. Whitespace runs get no end-of-word
  marker, but pairs inside them merge like any other pair.
- The vocabulary size is a ceiling. A small or repetitive corpus can stop below
  it once no pair appears more than `minimumFrequency` times.
