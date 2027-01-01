# std.str.text

Text analysis: edit distance and similarity over graphemes, word
normalisation, n-grams, and a tf.idf model that ranks documents against a
query.

```kestrel
import str.text

print("kitten".editDistance("sitting"))        // 3
print("kitten".similarity("sitting"))          // 0.5714285714285714
print("  Hello, world!  ".normalizedWords())   // [hello, world]
print("abc".charNgrams(2)?)                    // [ab, bc]

let model := text.tfIdf(["the cat sat", "the dog sat", "a cat"])
print(model.vocabulary())                      // [a, cat, dog, sat, the]
print(model.search("cat", 2))                  // [(2, 0.6053485081062916), (0, 0.5773502691896257)]
```

`import str.text` binds the module as `text`. The free functions take the
`text.` prefix; the types are named without one, so `text.tfIdf` returns a
`TfIdf`. The methods on `String` are called on the value itself, as in
`"kitten".editDistance("sitting")`.

## String methods

### `editDistance(other : String) : Int`

The Levenshtein distance: the fewest insertions, deletions and substitutions
that turn the receiver into `other`. Both strings are read as graphemes, so an
emoji made of several code points counts once.

| Argument | Meaning |
|---|---|
| `other : String` | The string to measure against. |

```kestrel
print("kitten".editDistance("sitting"))   // 3
print("same".editDistance("same"))        // 0
print("".editDistance("abcde"))           // 5
print("👩🏽‍🚀".editDistance("😀"))            // 1
```

Two rolling rows hold the matrix one row at a time. For strings of $m$ and $n$
graphemes the distance takes $O(mn)$ time and $O(\min(m, n))$ memory.

### `similarity(other : String) : double`

The edit distance scaled by the longer string, then taken away from one:

$$1 - \frac{\operatorname{editDistance}(a, b)}{\max(|a|, |b|)}$$

| Argument | Meaning |
|---|---|
| `other : String` | The string to compare with. |

Two empty strings are equal, so their similarity is $1.0$. Every other pair
gives a value from $0.0$ to $1.0$.

### `withoutAccents() : String`

The string with plain letters for those with marks: `Élan` gives `Elan`.

### `naturalKey() : String`

A key that sorts names as a person does: without case and accents, and with numbers by their size.

```kestrel
print(["Lesson 10", "lesson 2"].sorted(key = x => x.naturalKey()))   // [lesson 2, Lesson 10]
```

### `normalizedWords() : List[String]`

The words of the string, ready to be counted. The text is lower-cased, and every
grapheme that is not a letter or a digit ends the current word. Whitespace,
hyphens and punctuation split words the same way, and empty pieces are dropped.

```kestrel
print("  Hello, WORLD!  ".normalizedWords())   // [hello, world]
print("state-of-the-art".normalizedWords())    // [state, of, the, art]
print("don't stop".normalizedWords())          // [don, t, stop]
print("Café déjà vu".normalizedWords())        // [café, déjà, vu]
```

### `charNgrams(n : Int) : List[String] or Error`

Every run of `n` consecutive graphemes, in order. Each n-gram is a `String`.

| Argument | Meaning |
|---|---|
| `n : Int` | The width of a run, from 1 to the grapheme length. |

A width below one or above the grapheme length has no answer. The function
returns an error whose message starts with `E_TEXT_NGRAM_RANGE`:

```kestrel
print("abc".charNgrams(2)?)    // [ab, bc]
print("a😀b".charNgrams(2)?)   // [a😀, 😀b]
```

## Document functions

### `words(value : String) : List[String]`

The words of a document. This is `value.normalizedWords()` as a free call, so a
query and the documents it searches share one tokenisation.

| Argument | Meaning |
|---|---|
| `value : String` | The document text. |

### `wordNgrams(words : List[String], n : Int) : List[String]`

Every window of `n` consecutive words, joined by one space. A width below one, or
one wider than the list, gives an empty list.

| Argument | Meaning |
|---|---|
| `words : List[String]` | The words, in order. |
| `n : Int` | The number of words in a window. |

```kestrel
print(text.wordNgrams(text.words("the quick, brown fox"), 2))
// [the quick, quick brown, brown fox]
```

## The tf.idf model

### `tfIdf(documents : List[String]) : TfIdf`

Builds a bag-of-words model. Each document is tokenised with `words`, and the
terms of the whole corpus form the vocabulary. The inverse document frequency is
smoothed:

$$\operatorname{idf}(t) = \ln\left(\frac{1 + N}{1 + n_t}\right) + 1$$

where $N$ is the number of documents and $n_t$ is the number of documents that
contain the term. Smoothing keeps a term that appears in every document at one
rather than zero.

| Argument | Meaning |
|---|---|
| `documents : List[String]` | The corpus, one string per document. The position of a string is its document index. |

### `vocabulary() : List[String]`

Every term of the corpus, sorted. The order depends only on the texts, not on the
order the documents were read.

### `idf(term : String) : double`

The smoothed inverse document frequency of `term`, from the formula above. A term
the corpus does not hold has no entry; the answer is `0.0`.

### `vector(document : String) : Map[String, double]`

The document's term weights: each term count times its idf, scaled so the vector
has unit length under the L2 norm. A document with no vocabulary term gives the
empty map.

```kestrel
let model := text.tfIdf(["the cat sat", "the dog sat", "a cat"])
print(model.idf("cat"))            // 1.2876820724517808
print(model.idf("dog"))            // 1.6931471805599454
let weights := model.vector("the cat sat")
print(weights.get("cat"))          // Some(0.5773502691896257)
```

### `similarity(left : String, right : String) : double`

The cosine of the two document vectors: their dot product, because both vectors
are already unit length. An empty vector on either side gives `0.0`.

### `search(query : String, limit : Int) : List[(Int, double)]`

Documents with a positive score against the query, best first, at most `limit` of
them. A tie goes to the smaller document index. A query with no known term scores
nothing, so the result is empty.

| Argument | Meaning |
|---|---|
| `query : String` | The text to search for, tokenised like a document. |
| `limit : Int` | The most results to return. A value below one returns none. |

```kestrel
let model := text.tfIdf(["the cat sat", "the dog sat", "a cat"])
print(model.search("cat", 2))   // [(2, 0.6053485081062916), (0, 0.5773502691896257)]
```

Document 2 holds two terms and document 0 holds three, so `cat` takes a larger
share of document 2's unit vector.

## Notes

- An empty corpus has no vocabulary. Every `idf` is `0.0`, every `vector` is
  empty, every `similarity` is `0.0`, and every `search` returns nothing.
- The model counts terms, so word order inside a document does not change its
  vector.
- Terms are kept as they appear: `"cat"` and `"cats"` are different terms, and
  no stop-word list drops frequent words.
- Emoji are graphemes. `"😀😀"` has length two, and one insertion turns it into
  `"😀😀😀"`.
- For a corpus of $N$ documents with $w$ words each and a vocabulary of $V$
  terms, building the model takes $O(Nw + V)$ time, and a search takes
  $O(NV)$.
