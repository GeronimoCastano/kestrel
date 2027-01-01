# Changelog

All notable changes to Kestrel. Versions follow the policy in the README:
within a minor line, a patch release fixes bugs; a syntax or feature change
bumps the minor number.

## Unreleased

- The editor describes every function and type of the libraries, and so does `kestrel lsp` for what the compiler provides, such as
  `byteLength` and `fs.readFile`. 889 of them showed only their signature. Wrong lines in the plotting reference are corrected.
- The editor offers `exp` after a `double`, and the methods of a `List` after `Bytes`.
- `Bytes` cross to a C function that takes `const uint8_t *` and a length, without a copy, and `readBytes` reads from a pointer to
  `unsigned char`. Such a pair was a pointer and a number before. A number from C can be printed, and a constant from a header can be a
  pattern of `match`.
- The error for a name that a library lacks says which copy of the library was read.
- `(?i)` ignores case in every alphabet, and a pattern of `std.regex.backtrack` is made up to 100 times faster.
- `kestrel test` takes a folder of a package. A mistake in one file no longer gives errors about `mut` in the files that import it.
- A program whose functions call each other with large results compiles with GCC for Windows.
- `let n := read() otherwise { return }` takes the value of a `T or Error` or an Option, and leaves when there is none.
- An object that owns a function value moves out of its owner, as in `if let Some(job) := queue.next() { done.append(job) }`. A class
  whose constructor takes the function with `move` owns it. It counted as borrowed from the queue.
- A `Mutex` can be locked beside a task that uses it. `toArray` works where `T : Copy`.
- `Bytes` has an index, `for (b in bytes)`, `+` and the methods of a sequence. Int has `wrappingAdd`, `wrappingMultiply` and
  `shiftRightUnsigned`, a hexadecimal or binary literal may fill all 64 bits, and a double has `exp`. An Option has `any`.
- `json.parse(text)?.at("data").at(0).asString()` reads JSON without a type. What is missing gives `JNull`, and None at the end.
- A String has `withoutAccents`, and `naturalKey` to sort "Lesson 2" before "Lesson 10".
- `fs.removeAll` removes a folder with what is in it. A link in it goes, and what it points to stays. `binary.decompress` reads zlib
  data, and `binary.decompressUpTo` takes a limit instead of the exact size. A response of `std.http` has `text`.
- A locale keeps the day a week starts with in countries without data of their own, and `en-DE` writes dates and times as in Europe.
- Inside `(` and `[` a line may start with an operator. A method may be called `then`, `move` or `has`.
- Two modules may export a type of the same name as long as the file does not say it. A module of `KESTREL_LIBRARY_PATH` comes
  before the complaint about a folder of that name. C functions with `_Nullable` or `_Nonnull` in their types can be called.
- Names of two words are in camelCase everywhere, as `isBoundary` was. The old spellings are gone, and the error for one names the new
  one. On a String: `isAlpha`, `isAlnum`, `isDigit`, `isDecimal`, `isNumeric`, `isSpace`, `isUpper`, `isLower`, `isTitle`, `isAscii`,
  `isPrintable`, `isIdentifier`, `caseFold`, `swapCase`, `expandTabs`, `splitLines`, `removePrefix`, `removeSuffix`, `lStrip`,
  `rStrip`, `lJust`, `rJust`, `rFind`, `rIndex`, `rPartition` and `zFill`. Elsewhere: `iSqrt`, `io.ePrint`, `stats.stdDev` and
  `text.tfIdf`; `u16Le` to `f64Be` in `std.binary`; `argMax`, `argMin`, `matMul`, `dType`, `aRange`, `linSpace`, `randN`, `randInt`,
  `rSqrt` and `setDefaultDType` on tensors and Variables; `iLoc`, `iAt`, `nDim`, `dTypes`, `selectDTypes`, `asType`, `nUnique`,
  `nLargest`, `nSmallest`, `nGroup`, `fFill`, `bFill`, `iterRows`, `crossTab`, `autoCorr`, `corrWith` and `aggFunc` in KesDas;
  `barH`, `axHLine`, `axVLine`, `imShow`, `saveFig`, `supTitle`, `cLabel`, `cMap`, `colorBar`, `xErr`, `yErr`, `fiveThirtyEight` and
  `seabornWhiteGrid` in KesPlot; `feedForwardDim` in KesNet.
- `process.start` runs a program beside this one: read its output as it comes, write to it, give it a terminal, stop it. It works on
  macOS, Linux and Windows.
- `fs.watch` tells which files change below a folder. `fs.entries` lists a folder with what each name is, `fs.modified` gives the time
  of the last write, and `fs.realPath` a path without links.
- `std.regex.backtrack` matches patterns with lookahead, lookbehind, back references and `\G`, in the syntax of Oniguruma. `find` of
  both engines can start at a byte.
- `markdown.parsePlaced` gives the source lines of each block.
- `memory.swap` and `memory.replace` exchange the values of two places.
- A String has `byteFind`, `byteOffset`, `charOffset`, `isBoundary`, `byteFloor` and `checkedByteSlice`. A double has `roundToInt`,
  `floorToInt` and `ceilToInt`, an Array `truncate`, and any result `isError`.
- In a boundary file, `readText` and `readBytes` copy what C left behind a pointer. A NUL in a String that goes to C becomes U+FFFD;
  it stopped the program.
- An argument may change an object that an earlier argument of the same call reads, as in `xs.append(this.next())`. A closure that
  returns new values does not count as a borrow of what it reads, and one that changes a variable leaves the others free.
- Files that import each other know what each call borrows. The compiler assumed that a result borrows every argument.
- `import std.{json as j, fs}` names several modules at once. `let (mut a, b) := pair` makes one name mutable. A range may come out of
  an `if`, and a list compares with `[]` whatever it holds.
- The error for an unknown method names the module that adds it, if the program has one.
- A lambda may store the same parameter twice, as in `(p : String) => [p, p]`. The second copy of a computed value came out empty, and
  so did an item that a `filter` stored while testing it.
- KesNet loads the models that people publish for PyTorch. `loadSafetensors(model, path)` fills a model from a `safetensors`
  file, and an error names each weight that is missing or has another shape. `saveSafetensors` writes a file that Python opens.
- A KesNet model names its weights as PyTorch does: call `super()` and then `this.state.add("conv1", this.conv1)`.
  `model.namedState()` lists them. Models that call `addParameter` or fill `registered` work as before.
- KesNet stores `float32` values in 32 bits, which takes half the memory and runs faster. They took 64 bits and rounded after each
  step. `Variable.setDefaultDType("float32")` chooses the type of new values. The default stays `float64`.
- KesNet runs on the GPU of a Mac: `model.to("mps")` and `x.to("mps")`. `Variable.hasDevice("mps")` says if there is one.
- New layers: `Conv1d`, `ConvTranspose1d`, `ConvTranspose2d`, `Upsample`, `ZeroPad2d` and `RMSNorm`. `LSTM`, `GRU` and `RNN` take
  `layers` and `bidirectional`. `BatchNorm1d` takes sequences. Variable has `flip`, `pad2d`, `upsample2d`, `toBytes` and `fromBytes`.
- `std.numpy` reads and writes `.npy` and `.npz` files.
- `std.kesdas.parquet` reads and writes Parquet tables. pandas, Polars, DuckDB and Spark use them.
- `std.binary` has `decompress` for deflate, gzip, Snappy, LZ4 and Zstandard, and `decodeInts` and `encodeInts` for whole numbers of
  up to 64 bits. `encoding.crc32` runs in native code.
- `fs.readBytes(path, start, count)` reads a part of a file, and `fs.size(path)` gives its size.
- The language server lists the members of a Variable after a dot, and those that a class inherits.
- A file may import `public opaque function` and `public opaque type` declarations, with the axioms about them. The
  compiler ignored `public` and `package` before `opaque`, and no file could import one that had an opaque declaration.
  When two files each declare an opaque `f`, proofs keep the two apart.
- A word that has no meaning before `opaque`, as in `static opaque function`, is an error. The compiler skipped it.
- In a proof step `{ w }` is the set that holds `w`, as it is in the statement. `exact spanSubspace(A ∩ { w }ᶜ)` was
  `E_PROOF_TYPE`, because the compiler read the braces as a block.
- The editor lists opaque declarations in the outline and colors `opaque`. A `///` comment before one is in its hover and
  on its `kestrel doc` page.
- A goal shows `x < y` for two values of Real, or of another type whose order is a proposition. It showed `¬y <= x`. The
  proof state draws `<=`, `>=` and `!=` as one sign in its math view.
- Go to definition, references and rename read the names in the statement of an axiom.
- A file finds the packages that its own `kestrel.project` names when the folder you open, or run `kestrel` from, is one
  that holds several packages. The editor showed `E_MODULE_NOT_FOUND` on those imports. `--root` still wins.
- `kestrel doc` writes `f(a b : Int)` as the source does. It wrote `f(a b : Int, b : Int)`.
- A C function may take text and an Array in one call. The generated C did not compile.

## 0.12.0 - 2026-12-28

- A theorem names each parameter and assumption once, and a repeated name is `E_DUPLICATE_NAME`. With
  `theorem all(k : Int, k : One)` the two parameters traded types, and `kestrel check` accepted a proof of `5 = 6`.
  `kestrel check --trusted` did list that proof as not checked by the kernel.
- A proof without its last `}` at the end of a file is an error.
- `try { ... }` in a proof keeps what its block did. It ran the block again until it failed and then undid all of it, so
  `try { intro a }` did nothing. `repeat { ... }` stops before the round that fails; that round was an error.
- A tactic with a missing bracket, as in `simp [h }`, is an error, and so is a word in `try` that is no tactic. The proof
  passed when it did not need that line.
- A constant that depends on itself, as in `const A : Int = B + 1` beside `const B : Int = A + 1`, is `E_CONST_CYCLE`. The
  check passed, and then the compiler crashed or built a program that never ended.
- A constant, class, enum, trait or alias inside a class is `E_MEMBER`. The compiler skipped it, with any mistake in it, and
  nothing could name it. `trait B extends A` is `E_TRAIT_EXTENDS`; the form was ignored, and `trait B { has A` is the one that works.
- A generic function that calls itself with a longer type each time, as in `f([x], n - 1)`, is `E_NATIVE_TYPE`. The compiler
  never came to an end.
- A header that names a type parameter twice, as in `f[T, T]`, is `E_DUPLICATE_NAME`.
- An enum case with a type that does not exist, as in `Circle(Dubble)`, is `E_UNKNOWN_TYPE`, as it was for a record or a class.
- The length of an enum is a `Nat`. `enum Vec[T](n : Int)` and `(n : Missing)` passed the check; they are `E_INDEX_TYPE`.
- KesNet had wrong gradients, some of them since 0.1. `exp` gave $x e^x$. `expm1`, `log1p`, `rsqrt`, `sin`, `cos`, `tan`, `asin`,
  `acos`, `atan`, `sinh`, `cosh`, max pooling, the weights of a layer norm and a computed bias were wrong or got no gradient.
  Tests now compare the gradients with finite differences. Train a model again if it used one of these.
- `gelu` uses the formula of PyTorch. It was off by up to 3 percent. A `TransformerEncoderLayer` has a ReLU between its two
  linear layers; without one they acted as a single layer.
- `Adam` with `weightDecay` applied the decay twice. All seven optimizers now match NumPy versions of their formulas.
- Batch norm in `eval()` mode uses its running statistics. It used those of the batch.
- `backward()` a second time on one graph stops and names `retainGraph`, and so does a value that changed in place after the
  calculation used it. Both gave wrong gradients. `backward(true)` twice counted the inner gradients twice.
- `2.0 / x` and `3.0 - x` on a Variable had their sides swapped, `Variable.randLike` gave zeros, and `dot`, `log2` and `log10` did
  not build. A graph of 200,000 steps no longer fills the stack.
- `kestrel check` knows the type of each argument of a Variable function, so `Variable.zeros((2, "a"))` is `E_TYPE`. Clang
  refused such calls.
- `rolling(n).sum()` and `.mean()` in `std.kesdas` forget a value once it leaves the window. After `1e16` the sum of 0.1 and 0.2
  was -1.7, and an infinity made each later row NaN.
- `ewm(alpha, adjust = false)` gives the right values after a missing row. `str().zfill(4)` writes `-005`; it wrote `00-5`.
- `str().swapcase()` changes the letters; it changed nothing. `str().slice(-3, -1)` counts from the end as Python does, and
  stopped the program before. `get(-1)` gives the last character, `center` pads as `String.center` does, and `splitPart` gives
  a missing value for a text without that part.
- Expanding windows, `ewm`, `interpolate` and rolling `min`, `max`, `median` and `quantile` are fast on long columns.
  `expanding().median()` on 40,000 rows took 51 seconds and takes 0.4.
- `Triangular` with its mode at one end has the right `cdf` and samples; both were uniform. `Poisson` and other
  distributions keep their digits where `cdf` is close to 0.
- `rfl` proves an equation that a name stands for, such as `same(x, x)` with `function same(a b : Int) : Prop = a = b`.
- New operator `≫`, or `\bind`, for steps that each return an Option, a List or a type of your own: `Some(12) ≫ half ≫ half`.
  `m ≫ f` calls `m.flatMap(f)`, so your type needs that method and nothing else. In `a => half(a) ≫ b => Some(a + b)` a
  later step uses an earlier value. The formatter gives each step of a long chain its own line.
- The editor shows the type of `xs.map(half)` and other calls that take a function by its name.
- A text that you compared, as in `if name == "a"`, stays a String. `let mut best := name` in that branch took only "a", and
  `x => if x == "a" then x else y` did not compile. A restricted text such as `"GET" or "POST"` works with `+`, `<`, brackets
  and all String methods.
- A case of an enum can start like the type it holds: `Str(String)`, `Int(Int)`, `L(List[Int])`. Its first payload got lost.
- Your own record, class or enum case called `E` works. The number `E` of `std.math` took its place.
- `?` on `Int or Wrong`, where `Wrong` is a plain enum, says to write `enum Wrong extends Error`. The hint said that the call cannot fail.
- `p.copy(x = 3)`, `p with { x = 3 }`, `[T : A & B]`, `record R(...) has Named` and `enum J has Named` get a hint with the form to write.
- `other : Self` in the body of a trait's method has the methods of the trait, as in `this.area() > other.area()`.
- `counts[word] = 1` on a MutMap names `put`. The first hint said to parse the word as a number.
- An import of a name that the module does not have says to check the name. It said to make it public.
- An assignment to a parameter says what to do with it. The hint said to use `let mut`, which a parameter cannot have.
- A function that calls itself on every path, such as `name() : String = this.name()`, gets a message of Kestrel's own.
- `let a := match make() { Not(q) => q, w => w }` keeps the value that `make()` gave. `a` pointed into memory that the program
  had freed, so it could print wrong text or stop. A function that gets a part of an enum value and stores it in a new value,
  such as `Not(part)`, had the same error. Both are in 0.11.0 too.
- `look(if first { p } else { q })` leaves `p` where it is. A branch, a `match` arm or a block that something only read took
  the object out of `p`, and a later use of `p` found 0, an empty field or "An exhaustive match reached no case". The same
  holds for `(if first then p else q).n` and for `let part := if first { p.inner } else { None }`. This error is in 0.11.0
  too.
- The borrow rules see through a branch. `(if first { a } else { b }).n = 9` on read-only parameters gives
  `E_MUT_PARAMETER`, and a change of `p` while a view from such a branch is in use gives `E_BORROW_CONFLICT`.
- `Some(match a { Some(i) => i, None => Item(1) })` moves `i` out of `a`. It read freed memory, and in a tuple Clang refused
  it.
- `Full(big)`, where the case takes an Item and `Big extends Item`, is an error of `kestrel check`, and so is `put` with such
  an object. The check passed, and Clang then refused the program.
- Two equal values of `record Node(n : Int, next : Option[Node])` are equal. `==` gave false when both had a `next`, and a
  Set, a Map and `distinct` took them for different keys. This error is in 0.11.0 too.
- `a == b` compares two Arrays by their items. The check passed, and the build then refused it.
- Lists, Options, Sets and Maps are fast keys. A set of 16,000 sets took 4.5 seconds and takes 0.02.
- `Array.pop()` and `Array.get(i)` work for items that hold an Option of their own type, and `Arena.get` for every record.
  `if first { items[0] } else { items[1] }` works for an Array of objects. Clang or the build refused these programs.
- A part of an enum value works in a tuple, a Map, a `let mut` and as a key. An enum that holds an Option or a List of itself
  works with `??` and `get`. Clang refused such programs.
- A `Box[dyn Shape]` works inside an Option, a Map, a tuple and a `Box[dyn Shape] or Error`, and with `first`, `last`, `find`
  and functions that you pass. The program read freed memory or Clang refused it. The same errors are in 0.11.0.
- `return total([item])` with a `List[&Item]` over a local keeps `item` until the call ends. The last call of a function
  read `item` after the function had ended, and so did `return shown(maker.give())` with a trait object.
- `(item, 1)` works as a `(&Item, Int)`, and `Channel.receive()` for items that hold an Option of their own type.
- A function that calls itself last and returns a String or a record runs at any depth in `kestrel run` and `kestrel test`.
  Those builds record the calls, and at some 100,000 calls the stack was full.
- A method cannot change a part of `this` that a name still reads. `let item := this.items[0]`, then `this.items = Array.empty()`
  and `item.name` read freed memory. It gives `E_BORROW_CONFLICT`, as it does for a variable, and so do a loop over `this.items`
  that changes it and a function value that does either. The hole is in 0.11.0 too, so code that passed may get this error.
- `items.clear()`, `remove`, `insert` and `reverse` on an Array count as changes, so `let o := items[0]`, `items.clear()` and
  `o.name` give `E_BORROW_CONFLICT`. The same holds for each function of an `extend` block with a `mut` first parameter. With a
  `move` one the call takes the value, and a later use gives `E_USE_AFTER_MOVE`. A result that is a part of the receiver keeps
  it borrowed. These programs read freed memory, also in 0.11.0.
- A lazy sequence such as `let names := items.map(f)` over an Array borrows the Array, and so does a loop over
  `items.filter(f)`. A change before the last use of `names` gives `E_BORROW_CONFLICT`. The program read the changed Array.
  `items.map(f).toList()` gives a List of its own.
- The borrow rules know that `return`, `break` and `continue` leave. `if done { this.clear(); return }` is fine before a later
  use of `item`. So are `this.remove(item.id)` and `items.append(Item(first.n))`, because the call reads those values first,
  and `if let Some(card) := deck.draw() { … }` where `draw` changes the deck.
- A `requires` check runs again after a change that the compiler overlooked: `if n > 0 { clear(); half(n) }` where the lambda
  `clear` sets `n` to 0, `b |> zero` before `read(b)`, and a condition that held inside an inner `if` alone. The call skipped
  its check and ran with a value that breaks the condition, also in 0.11.0.
- `(n, m) = (0, 1)` counts as a change of `n` and of `m`. A proof of `n > 0` from before that line still passed as
  evidence, also in 0.11.0, and so did a lambda that reads `n`, which now gives `E_BORROW_CONFLICT` as `n = 0` does.
- `(count, method) = (2, "POST")` reads each item as the place it goes to, so a Nat, a double and a restricted text work as
  they do in `count = 2`.
- A tuple, an enum case, `Some`, `Map`, `MutMap.put` and `box` can hold a function: `let step := (x => x + 1, "next")`. The
  check passed, and Clang then refused the program. The same holds for a local function that returns a function around it.
  A tuple and a `box` can hold an `Int or Error` too.
- `let zeros : List[double] = [0 for i in 0..3]` gives doubles, as `[0, 0, 0]` does.
- `xs + [1]`, `xs == [1]` and `[..[1]]` read the written list as `xs` does, so the 1 is a double
  beside a `List[double]` and a Nat beside a `List[Nat]`. The same holds for a written tuple,
  `Some`, `Map` and `Set` in `==`. A wrong item gets an error of its own.
- `Some("a")` fits an `Option[Int or String]`, and `box(3)` fits a `Box[Int or String]`. The
  compiler took the argument's type and refused both.
- A name in a pattern takes the whole value where its type is the whole union. A generic
  `match o { Some(x) => ..., None => ... }` stopped the program for an `Option[Int or Error]`
  that held an error, `let (a, b) := pair` read an error as an Int, and `n` in a `match` over an
  `Int or String` missed the String.
- `drop`, `chunks`, `partition` and `distinct` work on an `Array[Bytes]`.
- A function of an `extend` block checks its bounds. `[P()].distinct()` on a class without `Equals` gives `E_TRAIT_BOUND`, as
  a call of `f[T : Equals]` does.
- `area(s : Shape)`, where `Shape` is a trait, says to write `&dyn Shape`.
- `std.math.symbolic` writes `2 * 3y`, `(-3)^2` and `1 / (-x * y)`. It wrote `23y`, `-3^2` and `1 / -x * y`. The derivative
  of `u ** 0.0` is 0 where `u` is 0. It was NaN.
- `Rat.toDouble()` gives the nearest double. `10 ** 5 / 10 ** 295` gave 0 and `10 ** 295 / 10 ** 5` gave infinity.
- `std.toml` refuses `[[a]]` after `a = [1]`, as TOML does. It added a table to the array.
- `x := 5` without `let` is an error of `kestrel check`. The check passed, and the build then named a missing feature.
- More forms of other languages get a hint: `->` in a `match`, `x -> x + 1`, `if test:`, `/* */`, `<>`, `[Int]` as a type, `Map("a": 1)`,
  `constructor(...)`, `"%d" % n`, `if` on an Option and `xs.length` without `()`.
- `add(3)(4)` can return a List or a record. The compiler said that the result borrows a temporary value.
- `!xs.contains(x)` and `-(if small then 1 else 2)` compile as the result of a function that returns `Bool or Error` or `Int or Error`.
- `xs + [parse(line)?]` works when `parse` returns an Error type of your own, as in `Int or ParseError`. Only `Error` worked.
- `x = x`, `x <= x` and `x.max(x)` compile, and so does `xs.flatMap((x => Some(x + 1)))` with parentheses around the function.
- `class Dog has Animal {`, `Box(x)`, `Map(pairs)`, `twice(0)` where `twice` changes its argument, and a match on a `None`
  without a type get an error that says what to write. So does a `map` without `toList()` inside `flatMap`.
- `http.requestBytes("POST", url, data)?` sends `Bytes` and reads a reply that is not text. `http.getBytes` did this for GET
  alone.
- `fs.resource` finds the package's files in `kestrel test`, as it does in `kestrel run`.
- `import shapes` and `import shapes.{Circle}` work together in either order. The second order was refused, and `kestrel fmt`
  sorts imports into it.
- `fs.appendFile` and `fs.appendBytes` keep every line on Windows when several programs add to one file at once.
- macOS loads the libraries of `std.sql`, `std.redis`, `std.crypto`, `std.http` and `std.image` from Homebrew, `/usr/local/lib`
  and the system. It also looked in the folder you ran the program from, where a stranger's file could wait. On Windows,
  `process.run` with a list and these libraries skip that folder too.
- `crypto.signToken` and `checkToken` refuse a secret with fewer than 32 characters. RSA keys with an unsafe exponent, such
  as 1, are an Error.
- `process.run` gives an Error for a command with a NUL character, and `process.env` gives `None`. Both stopped the program.
- `path.walk`, `kestrel test` and the editor's search for references end in a folder with links to itself.
- `std.toml` refuses keys that nest more than 256 deep, and `std.markdown` reads texts made to be slow in time.
- A field whose type needs an import, such as `taken : DateTime`, gets an error that names the import. It asked for a type
  parameter.
- The editor fixes more mistakes with one click: a missing `mut` or `with Effects`, a misspelled member, `"a" + n`
  without `.text()`, a body that needs braces, `for x in xs` without parentheses, `=` for `:=`, and words of other
  languages such as `and`, `elif`, `def`, `var`, `null` and `new`.
- `std.image` reads WebP pictures and writes them with `image.writeWebp(photo, "photo.webp")?` and `image.encodeWebp`.
  This needs Google's libwebp on the computer, and a program that meets no WebP picture runs without it.
- `std.sql` works with MySQL and MariaDB: `sql.connect("mysql://user:password@host/shop")?`. Queries, transactions,
  migrations and `sql.decode` are the same as with SQLite and PostgreSQL. A server on another computer must prove who it
  is before it gets the password.
- `kestrel run` and `kestrel test` compile a large program in parts, on all processors at once. A Kestrel UI app starts
  in 3.6 s instead of 11.4 s. `kestrel build` still compiles such a program whole, for speed, in 9.2 s instead of 11.1 s.
- `kestrel test` checks the files of a package at the same time. The 233 tests of Kestrel UI finish in 62 s instead of
  104 s.
- `kestrel check` reads C headers while it checks, and a build asks once whether a function returns a borrow. Checking a
  Kestrel UI app takes 0.57 s instead of 0.71 s, and writing its C 0.22 s instead of 0.45 s.
- A function whose `if` gives a borrowed value in one branch and returns one in the next compiles. It stopped with
  `E_NATIVE_OWNERSHIP`.
- A file with more than about 400 functions passes the ownership check. It stopped with `E_BORROW_LIMIT`.
- `std.xml` reads and writes XML: `xml.parse(text)?.all("item")` gives the entries of a feed, and `item.textOf("title")`
  a text. It never reads the entities that a document declares.
- `markdown.fromHtml(text)` reads HTML into the blocks that `markdown.parse` gives, so the article of a feed shows in a
  `ui.markdown` view and `markdown.toHtml` writes it back without its scripts.
- A function can end with `while true { ... }` when a `return` inside gives its value. Before, it needed another value
  after the loop. `@verified` follows such a loop too.
- One process can build two projects that use a standard module such as `std.xml`. The second one stopped with
  `E_NATIVE_DECLARATION`, because the module's checks named the built-in methods by the first project's folder.
- A program that declares `main` and never calls it gets a warning from `kestrel run` and `kestrel build`. It printed
  nothing and gave no reason.
- A file with 2000 enums and a `match` for each checks in 0.13 s instead of 18 s. One with 2000 classes takes 0.46 s
  instead of 3.4 s.
- `Some(x)` with an `x` taken out of a recursive enum, as in `Neg(x) => Some(x)`, compiles. Clang refused the C.
- `xs.inserted(i, x)` is the list with `x` at place `i`, as `insert` does to an Array. `xs.filter(y => y != x).inserted(i, x)`
  moves an item.
- The hint for `?` in a function value such as `x => parseInt(x)?` shows how to write its result. It named an internal
  type.
- A build that lacks a C library says to name it with `--link` on Windows and with LLVM's linker too.
- `json.decode` with `snakeCase = true` reads a number that stands apart in a name, so the field `line1` takes `line_1`
  as well as `line1`.
- `csv.decode` and `csv.encode` read and write rows as records of yours: `let sales : List[Sale] := csv.decode(text)?`.
  A tuple reads a file without a header. An error names the row and the column.
- `sql.decode` turns the rows of a query into records, tuples or single values, and `execute` and `query` take your own
  values: `db.execute("UPDATE orders SET cents = ? WHERE name = ?", (1500, "Ana"))`. A `List[SqlValue]` works as before.
- A function written for a type wins over one with the same name that takes any type. Before, such a call was refused.
- A `DateTime` is ISO 8601 text in JSON, and so in CSV, TOML and SQL: `"start":"2026-11-15T09:30:00Z"`. Before, it was
  an object with six fields. `json.decode` still reads that object, and `json.schema` says `date-time`.
- `datetime.parse(text, "%d/%m/%Y")` and `datetime.format(t, "%A, %-d %B %Y")` read and write dates in any order.
  `datetime.parse(text)` also takes a time without seconds, a fraction of a second and the offsets `+02` and `+0200`.
- `%z` in `datetime.parse` also reads `GMT` and `UTC`, as the dates of feeds, e-mail and web servers have them.
- A type in a match arm, as in `t : Int => t`, gives one error that says to leave it out. Before, it gave up to 16.
- `xs.flatMap(f)` also takes an `f` that returns an `Option`, and leaves out each None.
- A function with several versions can go where a function is expected, as in `xs.map(datetime.format)`. A lambda after
  such a function knows the types of its parameters when all versions agree on them.
- One mistake in a function's result no longer brings an error for each line that uses it, and `r"say \"hi\""` says that
  a raw string ends at its next quote.
- `kestrel test tests/shapes.kes` runs the tests of one file, and `kestrel bench` takes a file too. `--help` after a
  command, as in `kestrel test --help`, shows how to write that command.
- Clearer messages for a function with the name of a built-in one, for `", ".join(words)`, and for a project file that
  is not in Kestrel's form. A message quotes the start of a long expression in place of all its lines.
- An import of a name that a module does not export says which module has it. The uses of a name whose import failed
  bring no further errors, and nor does a type with a mistake in it. An import that starts with the name of its own
  package says to leave that name out.
- A function value that can fail may give a plain value or use `?` in a short body, as in
  `let f : String -> Int or Error := t => parseInt(t)? + 1`. The compiler refused to build that when the call was nearby.
- A record or a class with its own `text()` that can fail or gives something else, such as the `Request` of `std.http`,
  prints by its fields. A program that printed one, or compared a list of them in a test, did not build.
- A type of yours with the name of a built-in or an imported one, such as `class Reader`, gives one error that says which
  of the two it is, and none for each use.
- A function body after `=` that has several statements, a `let` or a change gives one error, which says to use braces.
- `kestrel test` gives each test an empty folder, `KESTREL_TEST_FOLDER`, and removes it afterwards. Kestrel UI stores the data of a tested app there.
- `kestrel test` names a file whose assertions stand outside a `@test` function. They do not run, and nothing said so.
- A program with both `std.image` and Kestrel UI links. The two copies of the PNG and JPEG decoder had six names in common.
- `Response.json(value, status = 201)` in `std.http` replies with a value as JSON, in place of
  `Response(201, json.encode(value), "Content-Type: application/json")`.
- `while let Some(line) := file.nextLine()? { ... }` reads a file one line at a time, so it may be larger than the
  memory, and `io.nextLine()` does the same with standard input. `None` is the end; a failure stays an Error.
- A file with a syntax error brings no errors in the files that import it.
- `stronglyConnected` in `std.graph` no longer overflows the stack on a long path. `xs.groupBy(f)` takes time in
  proportion to the rows: 200,000 rows in six groups take 10 ms instead of 4.7 s. A graph node with thousands of
  neighbors gets new ones faster, and so do `lower`, `upper`, `casefold` and `slice` on ASCII text. A regex that starts
  with `^` or with a plain character skips the places where it cannot match.
- A loop after `=>` asks for braces, `datetime.now().format("%Y")` says to write `datetime.format(datetime.now(), ...)`,
  and `xs.sorted(reverse = true)` says to write `xs.sorted().reversed()`. `json.decode[Settings](text)` shows where the
  type goes, and `text.slice(1)` says to write `text[1:]`.
- `?` where no Error or None can go gives one error that names the form to use, as for `const n := parseInt(text)?`.
- A body that ends with a value where none is wanted marks that line and offers `let _ := save()?`. A constructor
  written with `or Error` and a `Map` written with `for` say which form to use. So do a `filter` or `map` with a
  function that has effects, `x is None`, `Set([1, 2])` and `Math.sqrt(2.0)`. An unknown member lists what the record or
  class has.
- A call with a wrong argument points at that argument. A wrong name brings the nearest one: `timeout` asks for
  `timeoutMs`. When every version of a function refuses the same argument, the message says which types it takes.
- A lambda for a function with several versions may return a plain value where all of them allow an error, as in
  `http.serve(8080, q => Response(200, "ok"))`.
- The editor lists the members of a lambda's own names, and of a call's result, while brackets on that line are still
  open, as in `button("Add", ui.on(move s => { s.`.
- `toml.decode` reads a configuration file into a record: `let config : Config := toml.decode(text)?`.
- `json.decode` also takes a `Json` value, such as a field that you kept for later, and `json.value(x)` gives the
  `Json` of a value. An error inside a larger value says where: `JSON at servers[1].port: "no" is not an in-range Int.`
- Fixed `std.csv`: the byte-order mark of a spreadsheet hid the first column, `parseRecords` refused a file with an
  empty line, and the error for an unclosed quote named the wrong line.
- Clearer messages for a loop over `m.items()`, for a call that needs the type of its result, for a wrong argument of a
  function with several versions, and for `kestrel run FILE` with the program's own arguments.
- A failed `assertTrue` or `assertFalse` shows the values: both sides of `assertTrue(n < limit)`, and `words` and `x`
  for `assertTrue(words.contains(x))`. Before, it said only that the condition was false.
- `image.writeJpeg(photo, "small.jpg", quality = 75)` and `image.encodeJpeg(photo)` in `std.image` write JPEG files.
  PNG files are now compressed. stb_image_write replaces our own PNG encoder.
- `std.image` reads JPEG: `image.read(path)` and `image.parse(bytes)` take PNG and JPEG files, and a phone's photo
  comes out upright. PNG files may now be interlaced, have 16 bits per channel or grey with alpha.
  Google's Wuffs, whose language rules out memory errors, replaces our own PNG decoder. The messages for a damaged
  PNG file changed with it.
- `Image.resize` averages every pixel when it shrinks a picture. Before, it read four of them, so a small copy of
  a photo looked jagged. Results for smaller sizes change, and a 12-megapixel photo takes 63 ms instead of 6.
  On that photo `flipHorizontal` takes 40 ms instead of 3 s, and `grayscale` 8 ms instead of 400.
- Fixed `std.crypto`, `std.encoding.sha256`, `std.datetime.zone` and gradients in a session and in Jupyter: they
  stopped with errors from the C compiler. A session also starts in half a second instead of 2.6, after the first time.
- Attention masks in `std.kesnet`: `causal = true` on `MultiheadAttention` and `TransformerEncoderLayer` hides later
  steps, so you can train a small GPT, and `attend(x, Some(paddingMask(lengths, steps)))` puts sentences of
  different lengths in one batch.
- Editor: the hover of a class, method or function of `std.kesnet` says what it does.
- Fixed: `print(x)` and `f"{x}"` with a `Variable` stopped with an error from the C compiler. They show its values.
- Fixed memory that was used after it was freed: reading a `Variable` out of a List, as in `parameters()[0]`, or
  out of a static field released it once too often. A program could stop or show wrong numbers later.
- Fixed sessions on Windows with the Clang of Visual Studio: the C compiler refused the session's runtime.
- `json.schema(snakeCase = true)` describes a type with the names that `json.encode(value, snakeCase = true)`
  writes, for a service that expects `max_tokens`.
- Editor: one unfinished line no longer silences the rest of the file. Hover, suggestions, signatures and type
  hints answer for every other line, also in a file that never parsed, and a proof with an unfinished line shows
  its goals together with the syntax error.
- Fixed a wrong result without an error: in `match next { Some(job) => { next = None; run(job) } }`
  the change of `next` also emptied `job`. The same happened in `if let`, `while let` and after
  `let (a, b) := pair`. The names of a pattern now keep their values.
- Fixed wrong results without an error, present since at least 0.11.0. `on && f()?` was always false when `f`
  returns `Bool or Error`, and so were `on && load(n).ok` and the same after `||`, in a `while` and in the
  `if` of a `match` arm. `xs.map(x => load(x).count)` gave zeros and `xs.filter(x => load(x).ok)` an empty
  list when the record also holds a String or a List. The compiler now also checks its own output for a value
  that is read after its scope dropped it, and stops the build when it finds one.
- `import c "lib/power.h"` also builds `lib/power.m` and `lib/power.swift` on a Mac, as it builds
  `lib/power.c` everywhere. `kestrel build --manifest FILE` lists these files and `lib/power.java` under
  `native`, so a packager can build them for phones.
- `examples/services` sends push messages through Apple and Google to phones and Macs whose app is closed.
  The guide Outside services shows it.
- `std.http` speaks HTTP/2 on Windows too, which Apple's service for push messages requires.
- `??` replaces an Error too: `parseInt(text) ?? 0`, or `load(id) ?? return Error("no such user")`.
  Before, it took only an Option. On an `Option[T] or Error` it replaces the failure alone, and a
  hint shows how to write the rest.
- `extend` adds methods to any class, record or enum, as in
  `extend Point { function dot(p : Point, q : Point) : double = p.x * q.x + p.y * q.y }`. Before, it
  took only built-in types. The type's own members win, and private fields stay private.
- `rng.choice(xs)` picks an item and `rng.shuffled(xs)` gives a List in a random order.
- A function that returns `Option[&T]` gives a plain value for items that can be copied, so
  `print(xs.find(x => x > 1) ?? 0)` and `stack.peek() ?? 0` work. Before, they were refused with
  `E_MOVE_BORROWED`.
- `json.encode(value, snakeCase = true)` and `json.decode(text, snakeCase = true)` use names such as
  `max_tokens` for `maxTokens`, as most web services write them.
- A new guide, "Outside services", with an example server that uses an AI model, S3 storage, email and search.
- `std.sql` checks the certificate of a PostgreSQL server on another computer before it sends the
  password. `?sslmode=disable` turns that off for a private network, as inside Docker.
- `name ?? "" != "y"` is still an error, because `??` takes everything on its right. The message now says so
  and shows where the brackets go.
- `print` takes any number of values: `print(name, age)` writes them with a space between, and
  `print(a, b, sep = ", ")` with a comma. `print()` writes an empty line.
- `std.crypto` checks passkeys: `newPasskey` and `checkPasskey` do the server's part of signing in
  with a fingerprint or a face. The sign-in example has a page for them that also takes passwords,
  and the browser offers what it has saved.
- `return`, `break` and `continue` may stand on the line after `??`. `kestrel fmt` breaks a long line
  there, and then refused its own result.
- The editor's member list belongs to the dot at the cursor. After a jump to another dot in an
  unchanged file it could show the members of the last one. The list after a type's name also has the
  static functions that `extend` adds.
- `encoding.sha256` and `encoding.hmacSha256` use HACL*, which its authors proved correct and which
  Python uses too. The compiler's own version is gone. Large texts take less than half the time.
- Two classes can hold each other when a List, an Array or an Option lies between them, as in a window
  that holds a panel and a panel that holds an array of windows. The compiler refused some of these.
- A small proof kernel now decides every theorem. Tactics, `simp` and `smt` only suggest
  steps to it, so a mistake in one of them can no longer make a false statement pass.
  `kestrel check --trusted` also lists a proof that the kernel could not check.
- `smt` proves most goals without Z3, including products, `/` and `%`. It leaves out an
  assumption that is not arithmetic; before, such an assumption made it fail.
- In a proof, `let (k, hk) := h` names the parts of an `exists`, an `and` or an `iff`,
  `cases h { Left(hp) => { ... } Right(hq) => { ... } }` names the sides of an `or`, and
  `rw [h] at k` rewrites an assumption.
- Three tactics look for a proof. `algebra` proves an equation from the laws of `+` and `*`,
  `arith` proves comparisons between numbers from the facts around the goal, and `auto`
  searches through short logical proofs. `auto?` prints the steps. A name from Lean such as
  `ring`, `omega` or `linarith` gives an error that says which word to write.
- A proof can use a function that calls itself on any smaller value, such as `gcd(b, a % b)`.
  The compiler looks for a number that gets smaller at each call. When it finds none, write
  the number: `function gcd(a : Nat, b : Nat) : Nat decreases b = ...`. `rw [gcd]` replaces a
  call by the function's body, and `simp [gcd]` does so where the facts decide its tests.
- Library code can read and write its caller's types as JSON. `T : json.Codable` accepts every
  type with a JSON form, and `json.schema()` gives the JSON Schema of a type, with its `///`
  text as descriptions.
- A lambda given to a function with several overloads takes its parameter types from the result
  that the caller expects, as it does for other functions.
- `std.http` reads a reply while it arrives. `http.events(url, event => ...)` follows an event
  stream, such as the answer of an AI service, `http.stream` hands over each line, and
  `http.download` saves a file with progress. Replies may arrive compressed.
- `std.markdown` reads Markdown with the tables, task lists and struck text of GitHub.
  `markdown.toHtml(text)` gives HTML that is safe to show, also for a stranger's text, and
  `markdown.parse(text)` gives a tree of blocks for an app that draws its own.
- `std.locale` writes numbers, amounts, dates and plurals as each language does. `locale("de")?`
  gives a locale, `l.money(12.5, "EUR")` gives `12,50 €`, `l.parseNumber(text)` reads what a person
  typed, and `chooseLocale(wanted, among)` picks the best of the languages that your texts have. The
  page of `std.locale` shows how to translate an app so that a missing text does not compile.
- The names of `let mut (a, b) := pair` and of a record pattern after `let mut` can change. The
  checker took such an assignment and the compiler then refused it.
- `kestrel fmt` lets related constants stand together. It put an empty line between them.
- A line that computes a value and drops it, such as `scores.put("Ada", 3)` or `n + 1`, is an
  error, `E_UNUSED_RESULT`. A Map, a Set, a List and a record give a new value, so such a line
  did nothing. The hint shows the line that keeps it, `scores = scores.put("Ada", 3)`. This
  refuses some programs that compiled before.
- A handler of `http.serve` can answer in pieces with `q.stream` and `q.events`.
- `http.post(url, Form(fields, files))` uploads files, and `q.file("photo")` reads them on the
  server. A request body can be `Bytes`.
- `Bytes` has `index`.
- `xs.toSet()` gives the different items of a List, an Array, a range or a lazy sequence as a Set, and
  `pairs.toMap()` makes a Map from pairs, as in `names.zip(ages).toMap()`.
- `"\u{1F600}"` writes any character by its number. `\u03bb` still works.
- An error says what to write. A type error names the conversion, such as `n.toDouble()`, `Some(n)` or
  `load()?`; a misspelled name suggests the nearest one; a library name says which module to import; and a
  form from Python, JavaScript, Kotlin, Swift or Rust names the Kestrel form. An editor offers most of these
  as a quick fix.
- `xs[-1]` with a written negative number is an error, `E_INDEX_NEGATIVE`. It always stopped the program.
- After `import std.kesnet.{`, the editor no longer offers names that cannot be imported.
- `fs.rename` replaces an existing file on Windows too.
- On Windows, a server that stops in the middle of a reply without a length gives a timeout
  Error. Before, `std.http` returned the part that had arrived as the whole reply.
- On Windows, `timeoutMs` ends a request on time and `cancel` stops one that waits for a silent
  server. Before, both could take seconds longer.
- A function that calls a callback and returns its Error compiles. Before, `return e` was
  refused as a borrow when the callback got a lambda.
- A callback with a parameter such as `String or Error` takes a plain `Error` or a plain
  `String`. Before, that call stopped at `E_NATIVE_OWNERSHIP`.
- `print(0.1)` shows `0.1`. A `double` prints the fewest digits that read back as the same
  number, in `print`, `f"{x}"`, JSON and CSV. Before, it showed `0.10000000000000001`. Printing
  is about five times as fast. Text that a program compares with old output may differ.
- `std.crypto` keeps passwords, encrypts data and signs tokens. `crypto.hashPassword` and
  `crypto.checkPassword` use Argon2id, `crypto.encrypt` and `crypto.decrypt` use
  XChaCha20-Poly1305, and `crypto.checkToken` reads the JSON Web Token that a sign-in service
  gives your app.
- `datetime.zone("Europe/Berlin")` knows the clocks of a place, with the operating system's own
  rules: `berlin.toUnix(...)`, `berlin.at(...)` and `berlin.format(...)` follow each change
  between winter and summer time. `datetime.localZone()` is the computer's zone.
- `if let Some(name) := user { print(name) }` needs no `else`, and
  `while let Some(job) := waiting.pop() { run(job) }` loops for as long as the pattern matches.
- A lambda can take its argument apart, as in `pairs.map(((name, size)) => size)`, and `_` takes
  an argument that it does not use.
- The right side of `??` can be `return`, `break` or `continue`, as in
  `let user := find(id) ?? return`, and `??` works with objects that cannot be copied.
- `x.round().toInt()` turns a double into an Int. The program stops when the number has a
  fraction or does not fit; `checkedToInt` still returns an Error.
- A chain of calls can go on in a line that starts with `.`, and `kestrel fmt` keeps such lines.
- Bytes taken out of a tuple can be returned as `Bytes or Error`.
- Suggestions and argument help in VS Code and Jupyter show the default of each library parameter.
- `std.mcp` offers a program's functions to AI agents over the Model Context Protocol.
  `mcp.tool("forecast", "The weather in a city.", place => forecast(place))` reads the record's
  fields and `///` text, so there is no schema to write, and `mcp.serve` answers the agent.
- Every Iterable has the methods of a List: `xs.map(f).sorted()`, `words.filter(long).length()`,
  `(0..n).chunks(3)`, `set.sorted()`. `take`, `takeWhile`, `find`, `findIndex` and `contains` stop
  as soon as they know the answer, so they work on a sequence without an end.
- An Array has `contains`, `insert`, `remove`, `clear` and `reverse`. MutMap and MutSet have
  `remove` and `clear`, MutMap has `keys`, `values` and `entries`, and Set and SortedSet have
  `remove`. Stack, Queue, MinHeap and MaxHeap have `isEmpty`.
- `map.toList()`, `map.first()` and `[p for p in map]` build. Before, they passed `check` and then
  failed.
- A method in an `extend` block can change its receiver, as in
  `extend Array { public function clear(mut xs : Array[T]) ... }`. Before, every call was refused.
- An unknown member names the one you may have meant: `xs.push(1)`, `text.substring(0, 2)` and
  `option.unwrap()` say which word Kestrel uses, and a typing mistake gets the nearest name.
- A crash on a thread that C code started says so. Before, the program could call it a stack
  overflow.
- `e.message()` gives the words of an Error for a person. A script that fails at its top level
  prints `error: Missing <input>`, without the `RuntimeError.Message("...")` around it.
- `json.decode` reads whole numbers past $2^{53}$ into an `Int` or a `Nat` without a loss.
  Before, it rounded `9007199254740993` to `9007199254740992`.
- `break` and `continue` work in an arm or a branch that gives a value, as in
  `let line := match read() { Error(_) => break, text => text }`.
- `kestrel fmt` could move a `return` after `=>` to the next line, where the parser refused it.
  The parser takes it there now, and `fmt` leaves a file alone when its own result would not parse.
- `kestrel lsp` suggests the methods of `Error`, List, String and the other built-in types, so
  editors without the VS Code extension have them too.
- A record of functions over a class, such as `Tool[S](run : (mut state : S) -> void)`, is a
  value like any other: it can be a final field and an item of a List.
- A comprehension may put each `for` and `if` on its own line. `kestrel fmt` does so when it does
  not fit on one, and drops the comma that `f(x,)` had when it was broken over lines.
- A generic function takes `void` for its type parameter, so `log(save())` works when `save`
  returns nothing. Storing `void`, as in `Some(save())`, gives a clear error at build time.
- A lambda picks the overload whose function takes as many arguments, and a function that cannot
  fail gets a hint when it is passed where `T or Error` is expected.
- A trait can state laws. `theorem assoc(a b c : Self) : (a * b) * c = a * (b * c)` inside a
  trait has no proof, and each class with the trait proves it. A theorem about every
  `M : Monoid` can use the laws, and then holds for each class. `algebra` uses them too.
- `extend Int { has Monoid ... }` gives a trait to a built-in type, with its laws. An extend
  block may hold `static function one() : Int = 1`, which `Int.one()` calls.
- A trait that declares `multiply(other : Self) : Self` gives its classes `*`, and generic
  code can use it. `add`, `subtract`, `divide`, `power` and `negate` work the same way.
  `M.one()` calls a static method of a type parameter's trait.
- A generic function whose bound is an operator trait, such as `[T : Negatable(Output = T)]`,
  compiles for classes. Before, the program type-checked and then failed to build.
- `apply` finds the arguments of a theorem about a defined proposition, such as
  `function divides(a b : Int) : Prop = exists k : Int, b = a * k`.
- Proofs read a list with a spread, such as `[y, ..rest]`.
- A theorem parameter can state a fact about an earlier one: `h : p(3)` or `h : even(n)`.
  Before, it was read as a type.
- `std.real` holds the exact real numbers for proofs, built without an axiom: their laws,
  the archimedean property and least upper bounds. The `std.real` that 0.11.0 removed was
  a module over `double`; this one cannot run.
- A theorem can speak of a `double`. `x.toReal()` is the `Real` that it holds, where the proof
  knows `x.isFinite()`. Proofs still read no arithmetic, order or `==` of a `double`.
- `requires` on an `opaque function` is an error. Before, it had no effect.
- `CommutativeRing` and `OrderedField` in `std.algebra` list the laws of numbers. A type
  that proves them can use `algebra` and `arith`, with literals, `/`, `**` and `abs()`.
- `Field` in `std.algebra` is a `CommutativeRing` with division, where 1 is not 0, and
  `algebra` divides in it.
  `VectorSpace[K]` lists the laws of vectors, and `algebra` proves equations between them.
  `[K : Field, V : VectorSpace[K]]` declares a space over any field, and a call finds `K`.
- A proof can name a law by the type that has it, as in `V.addZero(a)`.
- A function that returns `Prop` may match and call itself, as in
  `function member[T](a : T, l : List[T]) : Prop = match l { ... }`.
- `ext x` proves that two functions are equal from their values at `x`, and that two sets
  are from `x ∈ A ↔ x ∈ B`.
- `quotient Name = Base by relation { ... }` makes a type whose equality is a relation that
  you prove to be symmetric and transitive. `choose x : T, P(x)` names a value with a
  property, and `chosen(h)` proves the property. Both exist in proofs only.
- A statement can say `forall x ∈ s, P`, `exists x ∈ s, P`, `forall m n : Int, P` and
  `exists unique x : T, P`. `iff` works beside `↔`.
- `calc` chains `<`, `<=` and `iff` as well as `=`.
- `apply` finds a function from its values and reads through operators, so `f(y) - f(x)`
  matches `f(b) + -f(a)`. `ih(p)` passes a proof of the condition that `ih` waits for.
- A function can return a set that a property describes, such as
  `{x : Real | a <= x and x <= b}`. Only proofs can read one.
- mathlib covers real analysis: limits, series, rearrangements, continuity, derivatives,
  compact sets and the Riemann integral. It proves that a series that converges, but not
  absolutely, adds up to any number in some order.
- A generic class can prove the laws of a trait, as `Complex[K : OrderedField + Copy]` does
  for `Field`. Proofs read its operators, `!=` between its objects, and objects inside
  objects. An object equals the object made of its fields.
- `arith` uses an equation between two objects as one equation for each field. Messages
  show an object as `Pair(a = 1, b = 2)`.
- `rw [h, k]` applies `k` where `h` wrote something. Before, it skipped that place.
- `apply h(x)` uses the values you give to an assumption `h`. Before, it ignored them.
  `apply` also finds a value inside a function, so `h : forall i : Nat, sum(n, k => g(i, k)) = 0`
  proves `sum(n, k => g(3, k)) = 0`.
- In a proof, `a != b` between numbers means `not (a = b)`: `intro`, `exact` and `apply`
  read one as the other.
- A case may reuse a name, as in `Succ(m)` inside `induction m`. The new `m` is the smaller
  value. Before, some tactics still read the old one.
- `auto` proves an `if` from an order fact such as `k < m`, for values of any type.
- In a function that returns `Prop`, `v(0) + n` and `v(0) <= n` may mix an `Int` and a `Nat`,
  as in a theorem.
- `choose` works for a function into a field or a vector space.
- `rw [f]` and `simp [f]` open a function whose type variable has a bound, such as
  `[K : Field]`. When two rules of a `rw` undo each other, each one has a turn in the order
  you wrote them.
- mathlib has groups: subgroups, homomorphisms, kernels and Lagrange's theorem.
- mathlib has the mean value theorem, the fundamental theorem of calculus, and `exp`, `sin`,
  `cos` and `tan` from their series, with `sin(π) = 0` and Euler's identity. New files cover
  ideals of a ring, quadratic forms, topology, plane geometry, functions of two variables,
  fixed points, and probability with finitely many outcomes.
- `rw [h]` with `h : v = w` between objects also replaces the fields of `v`. Before, it left
  `v.x` as it was.
- mathlib covers vector spaces over any field: subspaces, linear maps, spans and
  independent sets. It proves that a space with a finite spanning family has a basis and
  that all its bases have the same size, and that matrix products associate. It also has
  complex numbers over an ordered field, and inner
  products with the Cauchy-Schwarz and triangle inequalities.
- A game with a `kestrel.project` file may import its own modules and other packages.
- `t(a, b)(h)` cites a theorem with proofs of its premises, `by { ... }` can stand where a
  proof is expected, and `byCases h : P` splits on a proposition.
- A `Nat` stands where a proof or a function that returns `Prop` expects an `Int`.
- Mathlib has limits, sequences, continuity and derivatives over `Real`, up to
  Bolzano-Weierstrass, Cauchy's criterion, the intermediate value theorem and the chain rule.
- Imported files whose proofs all checked are not proved again until they, their imports or
  the compiler change. `--trusted` proves everything.
- Numbers in proofs have no size limit, so `2 ** 100 > 2 ** 99` has a proof.
- `@verified` before a function asks for a proof of its `ensures` clauses. A loop states what
  holds at each round with `invariant` lines, and `have h : claim by { ... }` proves a step
  inside a body. Clauses that are proved are not checked at run time, with or without
  `@verified`. An insertion sort written with a loop is proved in the tests.
- `ensures` and `invariant` take `forall` and `exists`. Such a function has to be proved.
- Proofs read `xs[i]`, slices, `sum`, `map` and `filter` of a List, and the new
  module `std.list` holds facts about them.
- Tactics open `a && b` and `a || b` like `and` and `or`. `auto` splits on an `if`, and
  `apply` takes an argument from the assumptions when only one fits.
- `std.rat` holds exact fractions. `Rat(1, 3) + Rat(1, 2)` prints `5/6`, a program can sort
  them or use them as keys, and `algebra` and `arith` prove facts about them.
  `1 / 2` is one half where a `Rat` goes, as in `let half : Rat = 1 / 2`.
- A quotient runs when its block has a function `normal` that picks one value for each
  class, with proofs that it does. `new(...) = Name.of(...)` gives a quotient a constructor.
- `Numeric` in `std.algebra` lets one function run on `double` and have theorems about the
  real numbers. `Real` has `sqrt()`, and `π` and `pi` name the circle constant everywhere.
- A decimal and `**` take the type of numbers around them. `0.5 * x` and `x ** 3` work in a
  function of a `Numeric` type, and in a proof `0.75` is exactly `3 / 4`.
- `algebra` clears fractions whose denominators are products, such as `1 / (x * x * y)`.
- `rw [h]` and `simp [h]` use the assumption `h` when a theorem has the same name, as
  `exact h` does.
- `kestrel search "a * (b + c) = _"` finds theorems by what they say, and
  `kestrel search "chain rule"` by the words in their names and descriptions.
- Proofs read a generic function whose type parameter has a trait, and a trait's method
  means the one of the type at hand.
- `n.toInt()` turns a `Nat` into an `Int`. The program stops when the number is above the
  largest `Int`.
- `arith` finds an absolute value or an inverse inside a function that it opens.
- `arith` handles sums with several fractions such as `x ** 2 / 8 + 7 / 256 * x ** 5`.
- A proof may write `m - n` for two naturals as soon as the facts around it give `n <= m`.
- `x * v` scales a vector of a `VectorSpace`, in programs and in proofs. It means
  `v.scale(x)`, and `2 * v` and `0.5 * v` work for any field.
- A `match` on a `Nat` takes written numbers: `0`, `1` and `Succ(Succ(k))` cover every case.
  Before, a program with such a match failed to build.
- In a proof, `k + 1` is `Succ(k)`, so `rfl`, `rw [f]` and `simp [f]` open `f(k + 1)`.
- Proofs read tuples of up to eight parts, in statements, in functions and with `cases`.
- `decreases` can rest on a theorem above the function that says why the number gets smaller.
- `cases h : f(x) { ... }` splits a value and says in each case what it equals.
- `simp [..] at h` and `pushNeg at h` change an assumption, as `rw [..] at h` does.
- `contradiction` closes a goal from `P` and `not P`, and `auto` uses an equation between
  two values of an enum.
- mathlib has the slopes of functions of a complex variable, finite measures and their
  integral, distributions, metric and connected spaces, and polynomials. It also has a
  verified search through a graph, greedy colouring, and steps with a state that can fail,
  with the three laws of a monad.
- The mathematics library is a package of its own,
  [kesmath](https://github.com/GeronimoCastano/kesmath). `mathlib/` is a copy of it that the
  compiler's tests check.
- `kestrel fmt` settles in one pass on a `match` written on one line inside another.
- The editor no longer suggests private members of a class from another file.
- The editor shows types inside a function whose type parameters hold brackets, such as
  `[K : Field, V : VectorSpace[K]]`.
- `kestrel fmt` keeps `apply (f(x)).left` as it is when the line is long. Before, it added a
  comma that made the parentheses a tuple.
- Proofs read `BigInt` as a whole number of any size.
- A `BigInt` copies like an `Int`. Before, passing one on ended the use of its name.
- `process.run(["git", "commit", "-m", message])` runs a program without a shell, so each
  argument arrives unchanged. `process.run(text)` still uses the shell.
- `process.env` and `process.run` could return a String that was not valid UTF-8. For that text
  `env` now gives `None` and `run` gives an Error.
- On Windows, arguments, environment variables, file names and folder listings keep every
  character. Before, a letter outside the system's old code page became `?`, and an accent
  in an argument stopped the program.
- `datetime.localOffset(seconds)` gives the local time zone's offset at any date.
- `base64Encode`, `sha256`, `hmacSha256` and `crc32` accept Bytes. `base64DecodeBytes` and
  `hexDecodeBytes` return Bytes, and `urlSafe = true` selects the URL form of Base64.
- `http.getBytes` reads a reply that is not text, such as an image. An `async` call can
  return Bytes.
- `random.secureBytes(count)` gives random bytes from the system's secure source, for tokens
  and session ids. `encoding.uuidV4()` and `encoding.uuidV7(millis)` use it when no `Rng` is
  given.
- `encoding.sameSecret(a, b)` compares two secrets in a time that does not show where they
  differ.
- A `scope` frees each spawned task soon after it finishes. Before, it kept all of them until
  the scope ended, so a long-running program used more and more memory.
- `std.sql` reads and writes SQLite and PostgreSQL databases: `sql.connect(address)`, then
  `execute`, `query`, `transaction` and `migrate`. Tasks share one `Database`, which keeps a
  pool of connections.
- `std.redis` connects to Redis through hiredis: `redis.connect(address)`, then `get`, `set`,
  `delete`, `command` for everything else, and `publish` and `subscribe` for messages between
  copies of a server. `rediss://` checks the certificate and its name.
- `http.serve(8080, answer)` answers HTTP requests with a function from `Request` to
  `Response or Error`. It limits the size and time of each request and finishes running ones
  when the program is told to stop. With `processes = 4`, a crash in one process leaves the
  others serving.
- `http.serve(8080, answer, live = room)` accepts live connections (WebSockets), and
  `http.connect("wss://...")` opens one. Both give a `Live`: `for (message in live)` reads and
  `live.send(text)` writes.
- A class or record with one method for `String` and another for `Bytes` calls the right one.
  Before, a call with Bytes ran the `String` method.
- `http.Response` and `http.BytesResponse` have a default for `headers`, and `withHeader` adds
  one safely.
- `kestrel fmt` keeps the space after `?` in `a? <= b?` and `match a? { ... }`.
- `examples/shop` is a shop server that takes payments with Stripe and PayPal. The new guide
  Payments explains it.
- `examples/signin` is a server that signs people in with Apple, Google, GitHub or any company
  that follows OpenID Connect. The new guide Sign-in explains it.
- A function parameter such as `work : Int -> T or Error` accepts a function that returns
  `Int or Error`. Before, only a function without an Error in its result matched.
- A call that cannot fail is no longer reported as a lost error (`E_UNUSED_ERROR`) in an `if`
  at the end of a function that may return one.
- A call that can fail on the last line of a `scope` is reported as a lost error
  (`E_UNUSED_ERROR`). Before, its Error disappeared. Write `save()?`.
- When the system has no more threads, `spawn` of a function that can return an Error gives
  that error through the scope. Before, the program stopped.
- Two modules can each have a type with the same name, and a program can use lists of both.
  Before, native code could take one type's layout for the other.
- `json.decode` and `json.encode` work with fields of type `json.Json`.

- The VS Code extension shows inline types and argument names again. From 0.10.0 to 0.12.0 an
  error in the extension hid them while the language server ran. The types now come from
  the compiler, a long line keeps all its hints, and a hint cuts a type of more than 60
  characters short and shows the rest on hover.
- The proof state in VS Code keeps its page between answers, shows the first syntax error of
  a proof that does not parse, and moves the cursor when you click a case. Goals have only
  the brackets they need.
- A file that imports a large mathematics library answers in the editor within a second
  after a compiler update. The proofs of its imports check in the background, and the proof
  state shows "checking imports" until they finish. Before, the editor waited a minute.
- The editor lists the members of literals, calls, indexed values, lambda parameters and
  generic fields, as in `"a b".`, `xs.first().` and `state.items[0].`. It gives argument
  help in those places too, and the list opens within a tenth of a second in a large app.
- Completion offers the built-in methods that it left out, such as `minBy`, `reversed`,
  `clamp` and `hypot`, and `withContext` and `mapError` on a `T or Error`.
- Hovers and argument help write a type that a call has not settled as `T`, where they
  printed `?0`, and `x.okOr(` no longer lists `x` as an argument.
- A constant works as a pattern: `match status { NOT_FOUND => ..., _ => ... }`. It may be an
  `Int`, `Nat`, `String` or `double`, may come from another module, and may sit inside
  another pattern, as in `Some(NOT_FOUND)`. A name inside a match pattern that is also a
  constant of the file used to be a new name, and now compares with the constant.
- `+` joins a List and a lazy sequence, so `xs.filter(f) + [9]` needs no `toList()`.
- `std.math` has `atan2(y, x)`.
- `kestrel doc` writes an example marked `ignore` as an ordinary code block. Some Markdown renderers printed
  such a block as text.
- A crash in C code is reported as `native code crashed`, and the system then ends the
  program with its usual signal. Before, the program reported a stack overflow.
- `check` refuses a List built from items that an Array or a map keeps, such as
  `rows.toList()` and `[..rows]` for an `Array` of a class, with `E_MOVE_BORROWED`. Before,
  `check` accepted it and `build` failed.
- A number or text passed straight to a union parameter, as in `f(1)` for
  `f(v : Int or String)`, builds when the body matches the other parts.
- `Series.where(mask, other)` builds when `other` is a Series.
- `f()?.map(g)` builds when `f` returns an `Option` or an `Error`. Before, `check` accepted it and
  `build` failed with `E_NATIVE_CALL`.
- `std.regex` skips the places where a pattern can't match and keeps its memory between searches. `GET|POST|PUT` and
  `(?i)get` find their matches in 1.5 MB of text in 12 ms instead of 63 and 38 ms.

## 0.11.0 - 2026-12-23

- Some names repeated a method or module that Kestrel already had, so this release
  removes them. The error for each old name says what to write:

  | Removed | Write |
  |---|---|
  | `std.str` | the methods of String, as in `text.trim()` |
  | `std.bytes` | `Bytes(values)`, `text.bytes()` and the methods of Bytes |
  | `std.set` | the methods of Set; `properSubset(s, t)` is `s.isProperSubset(t)` |
  | `std.real` | `double`, `std.math`, and `x.isFinite()` |
  | `text.substring(a, b)` | `text.slice(a, b)` or `text[a:b]` |
  | `xs.sortedBy(f)` | `xs.sorted(key = f)` |
  | `xs.concat(ys)` on a List | `xs + ys` |
  | tactics `rewrite` and `use` | `rw` and `exists` |

- `Queue` keeps its items in a `Deque`, so `dequeue` stays fast at any length. Before,
  it moved every item behind the front one. `Queue` has `size()`, and `Deque` has
  `first()` and `last()`.
- The manual covers `byCases`, `strongInduction`, `generalizing`, `calc`, class
  invariants and sealed traits.
- The proof checker accepted proofs of some false statements, and most of these led to
  a proof of `false`. It now refuses them:
  - A pattern such as `5` never matched `Succ(k)`, although `k` can be 4.
  - Two nested sets could swap their variables when `⊆` unfolded.
  - `apply` could use a theorem about one type for a goal about another.
  - A type that nothing determined, as in `foo([])`, matched every type.
  - Int and Nat stopped at 64 bits in some proofs. They have no largest value there.
  - `/`, `%` and `**` passed without a proof that the divisor is not zero or that the
    exponent is not negative.
  - `byCases` accepted a condition with no value, such as `n - 1 < 3` at zero.
  - `rw`, `simp` and `rfl` could drop a term with no value and close the goal.
- `byCases h : (n > 0)` and an assumption such as `(n > 0) = true` now show that
  `n - 1` has a value.

## 0.10.0 - 2026-12-23

- A record matches by its fields: `Point(0, y)`, `Point(y = 0, ..)` or `Point(..)`
  in `match`, `let`, `if let`, `for` and comprehensions. The compiler checks that
  the cases cover every value.
- A `for` loop or comprehension refuses a pattern that can fail, such as
  `for ((a, 1) in pairs)`, with `E_REFUTABLE_LOOP`. Before, the body ran for the
  items it should have skipped.
- A bare case of an imported enum inside a pattern, such as `Some(Red)`, is an error
  that says to write `Some(Color.Red)`. Before, `Red` was a new name there and matched
  every color.
- `let options : Options := args.read()?` fills a record from the command line.
  A field with a default becomes an option such as `--port 9000`, and a field with
  none becomes a required word. `--help` prints a page made from the record and its
  comments. `args.decode` reads a list of words, and `args.help` returns the page.
- A runtime stop, such as a division by zero, prints the calls that led to it, one
  `called from FILE:LINE:COL NAME` line for each. `kestrel run`, `kestrel test` and
  `kestrel build --hot` do this, and `kestrel build --trace` adds it to a plain
  build. `--no-trace` turns it off. A program that spends its time on tiny recursive
  calls runs slower with traces on.
- `kestrel lsp` goes to a definition, finds references, highlights and renames a name
  across the package, and searches its symbols. A rename checks the whole package
  first and refuses an edit that would break it or change what a name refers to.
- Hover in a proof shows the goals at the cursor, and an editor can ask for them with
  `kestrel/goals`. The server also offers quick fixes and shows the types of `let`
  bindings. `docs/editors/lsp.md` has setups for Neovim, Helix and Zed.
- `std.http` sends HTTP and HTTPS requests: `request`, `get`, `post`, `header`
  and a `Response` with a status, headers and a body. It uses libcurl on macOS
  and Linux and WinHTTP on Windows. A request takes a timeout and a body limit.
  A redirect to another host drops the `Authorization`, `Proxy-Authorization`
  and `Cookie` headers.
- `a..b` and `a..=b` make the same lazy range as `range`, so a loop can read
  `for (i in 0..n)`. `a..=b` includes `b`.
- `data[1:3]` slices Bytes, as it slices a List or a String.
- `kestrel fmt` writes a slice without spaces, as `xs[1:3]` and `xs[2:]`. Before,
  it wrote `xs[1 : 3]` and `xs[2 :]`.
- List literals take conditional items and splices:
  `[title, if expanded { panel }, ..rows]`. `if let` and `else if` work there too.
- Block strings: `"""` opens a string that runs over several lines and drops the
  indentation of its closing quotes. `r"..."` is a raw string, and `f"{x=}"`
  prints the expression with its value.
- Binary literals such as `0b1111_0000`, `Int.toBin()`, `Int.toHex()` and
  `parseInt(text, radix)` for radix 2 to 36.
- A record constructor can leave out a field that has a default. The compiler
  accepted these defaults before and ignored them.
- `json.decode` fills an absent field from its default, and an absent `Option`
  field is `None`. Before, both were errors. `ignoreUnknown = true` skips keys
  that no field has.
- A call can read a String, a number or another copyable value from an object
  that it also changes, as in `open(s, s.id)`. The call gets the value from
  before the change, so `copyOf` is no longer needed there.
- An async task can return a record in an `Error` union.
- Calling a generic function that has an overload with another number of parameters
  no longer crashes the checker.
- `kestrel build --hot` makes a development build that saves the state of its
  top-level `run(...)` or `runMessages(...)` call when it exits and restores it on
  the next start. Kestrel UI's `make dev` uses it. Other builds do not change.
- Moving or dropping a class with 16 fields or more clears only the fields that
  own memory. A Kestrel UI screen of 300 cards builds and draws with 10% fewer
  instructions a frame.
- `s = s + t` and `xs = xs + [x]` grow the string or list in place when nothing
  else holds it. Variables, fields and captured variables all do this, and so do
  `put`, `add` and `remove` on a Map or Set field.
- The checker takes less time on large programs. Number formatting, UTF-8 checks
  and products of large BigInts take less work at run time.
- A call with a parameter name that does not exist suggests the closest one:
  `borderRadius` gives "Did you mean `radius`?". The error lists 16 parameters
  at most, and a call without a required argument says which one it needs.
- `append`, `push` or `add` on a List now say what to use instead.
- `xs[i]` and `xs.get(i)` read a List whose items move, such as
  `nodes[0].height`. They lend the item, as an Array does, and changing it is
  refused with `E_LIST_WRITE`.
- An item taken from an Array that nothing else holds, as in
  `Array.generate(4, i => Job(i))[3]`, keeps that Array until the item is gone.
  It could read freed memory.
- `kestrel test` links the Kestrel UI engine when a test calls it, as
  `kestrel run` does. A program that imports a Kestrel UI module without calling
  the engine no longer needs the engine to build.
- The language server lists the members of a value taken by index or returned by
  a call, as in `nodes[0].` and `all().`. It listed every known name there.
- `kestrel build --emit-c FILE` writes the C and stops. Add `-o` to link the
  program too, as a build script that used both now has to.
- The VS Code extension moves to 0.11.0. Its type hints cover ranges, slices, List
  items, comprehensions, conditional items, block and raw strings, binary literals,
  `??`, `if` with blocks, and the fields of library records.

### Fixed

- The proof checker accepted proofs of false statements. These routes are closed,
  and a test suite of such arguments must now fail to check:
  - A type that holds a set of itself, or a function that takes itself, no longer
    enters a proof (`E_PROOF_SELF_CONTAINING`). Programs may still use it.
  - An induction hypothesis now needs every fact about the variable at the smaller
    value, including facts from `intro` and `have`. Proofs that used `ih` without
    them report `E_PROOF_ASSUMPTION`. When no branch uses those facts, `ih` holds
    without them.
  - `intro` with a name already in use introduces a new variable.
  - `rw` and `simp` leave a variable bound by `forall`, `exists`, a lambda or a set
    alone when a fact outside has the same name.
  - `apply`, `rw` and `simp` check the types of the values they infer.
  - `decide` settles equality only between plain data.
  - `cases` on an `opaque type` no longer treats it as a type without values.
  - A value given to a `forall` fact or to `exists` must come from functions that
    return.
  - An `opaque function` whose result type may have no values counts as an
    assumption, and `--trusted` lists the theorems that use it.
  - Recursion inside a lambda or a proposition, or through a trait, is checked.
- `simp [h]` also uses what the equation `h` says after the other rules simplify it.
- A long computation in a proof is refused instead of overflowing the stack.
- `s = s + f()` uses the value `s` had before the call when `f` is a named local
  function that changes `s`. It used the changed value.
- An open file in the editor can use the `package` members of its own folder. The
  editor reported `E_MEMBER_PRIVATE` where `kestrel check` accepted the file.
- A call to a generic function that does not fit names the argument that is wrong.
  It blamed the first argument with a type parameter.

## 0.9.0 - 2026-12-21

- An `if` expression may break the line before `then`, as it already could
  before `else`: `if a && b` on one line and `then 1 else 2` on the next.

## 0.8.0 - 2026-12-20

- `xs[i]`, `xs.at(i)` and `xs.get(i)` read a List whose items copy, including
  nested lists, tuples, records and options. `get` returns an Option. Writing
  through a nested index is refused with `E_LIST_WRITE`; use an Array.
- A class with at least one instance field, an initializer on every instance
  field and no declared constructor or base type gets an implicit `new() {}`.
- `propagate { ... }` passes the first unhandled error to the enclosing error
  context. It is shorthand for `try { ... }?`.
- `taskReady work` tests whether a task has finished without consuming its
  handle.
- Int has `leadingZeros`, `trailingZeros`, `hasBit`, `settingBit` and
  `clearingBit`.
- The language server answers hovers and completions from the last checked
  version while a new check runs, so an answer after an edit in a Kestrel UI
  file takes a few milliseconds instead of about a second. A hover shows the
  short signature, the description and an example.
- `kestrel serve` has a `build` request that keeps checked modules between
  builds.
- The VS Code extension moves to 0.10.0. Live Preview keeps the app running in
  the panel, with animation, scrolling, mouse and keyboard input. The editor
  shows either the completion list or the argument help. The grammar, the
  completions and the language server know the new task, error and bit forms.
- The Homebrew formula builds Kestrel UI 1.1.0 with the compiler.

## 0.7.0 - 2026-12-19

- `import kui.app` and the other Kestrel UI modules resolve from the Homebrew
  install, which now builds Kestrel UI 1.0.0 with the compiler. A program that
  imports `kui` links the engine and its libraries without `--link` flags, so
  `kestrel run app.kes` opens a window.
- `KESTREL_LIBRARY_PATH` names extra folders to search for modules, after the
  project's own files.
- `kestrel build --target OS[-ARCH] --emit-c FILE` selects another platform's
  `when target.os` branches and writes C for its toolchain. The operating
  systems are `macos`, `linux`, `windows`, `ios` and `android`.
- A `move` lambda may capture a copied value, such as an `Int` read from a loop
  item, after the loop's borrow ends.
- Generated C no longer asks for a guaranteed tail call when the result is a
  structure, which GCC and MinGW refuse.
- On Linux, a program that links named libraries records the `LIBRARY_PATH`
  folders, so it starts when only Homebrew has the library.
- `kestrel doc` writes the documentation of fields and constructors.
- The VS Code extension moves to 0.9.0. It previews a Kestrel UI app beside the
  code, opens it in a native window, finds references and renames across
  modules, links Kestrel UI hovers to the reference, adds Kestrel UI snippets
  and shows swatches for `0xRRGGBBAA` colors.

## 0.6.0 - 2026-12-16

- Classes, enums and generic bounds can spell `&&`, `||`, `!`, `==` and `!=`
  through operator traits. `Andable` supplies `both`, `Orable` supplies
  `either`, `Notable` supplies `invert`, and `Equatable` supplies `eq`. The
  `eq` result need not be Bool; `!=` negates it through built-in Bool negation
  or the result type's `Notable` instance. Bool `&&` and `||` keep their
  short-circuit behaviour; a declared logical operator calls its method.
- `std.kesdas.Series` implements the new traits. Comparisons and mask logic
  compose directly, as in `frame.filter(frame["x"] == 0 && frame["y"] == 1)`.
- `std.units` provides `Duration` in seconds and `Angle` in radians. They add,
  subtract, negate and scale by a double, and do not mix with each other.
- A function may omit its result annotation and have the result inferred.
  `infer function` also infers effects; `pure function` forbids them. Inferred
  effects propagate through calls and do not grant mutation or proof use.
- `alias Method = "GET" or "POST"` declares a restricted string drawn from a
  finite set of literals. Matches over one must cover every literal or have a
  fallback; an arbitrary `String` needs a checking branch first.
- `async function`, `await` and `scope` produce and join typed `Task[T]`
  values. Function types track whether a call is asynchronous.
- `Tensor.reshape((3, -1))` settles one negative dimension from the element
  count, both at check time for a known shape and at run time for a dynamic
  shape. The editor infers the same static result.
- The language server completes import paths, module members and call
  signatures, and hovers calls with the chosen overload. VS Code renders the
  TeX in those hovers and in signature help with the bundled offline MathJax
  images across themes and editor font sizes.
- Extension members complete and infer types more reliably, including
  `Tensor.` members when the server has no answer, `Option[T]` and enum-case
  members, and results of inferred-signature functions. Restricted strings
  highlight with color swatches.
- Assigned borrowing locals keep their new value alive, native C build errors
  name the Kestrel function, and the notebook session gets enough stack for
  deeply rendered figures. `Tensor` hover names a call the way the buffer
  spells it.
- The VS Code extension moves to 0.8.0 and Jupyter stays at 0.1.0.

## 0.5.0 - 2026-12-04

- A file that starts with `boundary` is the only file that may write C: `import c`,
  `import trusted`, `unsafe` and `handle`. Any other file that uses them is refused
  with `E_BOUNDARY_ONLY`. Application code calls the Kestrel functions a boundary
  file provides.
- A `const T *` parameter followed by an integer count in a C header is one
  `Array[T]` parameter, for `double`, `Int` (a 64-bit integer) and `Bool`. The
  count leaves the signature, and the call passes the items and then the length.
  Other pointers keep their own types.
- `handle Name : double` declares an opaque value that a boundary file makes.
  Importers pass it to functions, compare it with `==` and `!=`, and call
  `toDouble()`. Outside a declaration, `handle` is an ordinary name again.
- A session whose first entry is `boundary` may write C in its later entries.
- The VS Code grammar highlights `boundary` and `handle`. The extension moves to
  0.7.0.
- The compiler reports 0.5.0.

## 0.4.1 - 2026-12-01

- `kestrel doc` runs on Windows: it canonicalized paths into the `\\?\` form
  while the checker stored the plain drive path, so every run failed to find its
  own module.
- A C header's integer macros import on Windows. The preprocessor include uses
  forward slashes and the line markers compare under one path spelling.
- `fs.resource` resolves with forward slashes on Windows, so `resolve()` agrees
  with the declared path and with `endsWith`.
- The compiler reports 0.4.1. The VS Code extension stays at 0.6.0 and the
  Jupyter kernel at 0.1.0.

## 0.4.0 - 2026-12-01

- `record` values gain `p.update(y = 9)`, which builds a new record from the
  fields it names and carries the rest over. When a field cannot copy, the
  receiver moves; a class refuses `update` with `E_CLASS_UPDATE` and points at
  `copy`.
- A `DataFrame` reads `frame["column"]` and a `Series` reads `series[i]`, with
  the stop-on-missing behaviour of `Array` and `String`. `col()` remains the
  form that returns an error.
- Tensors gain `square`, `sqrt`, `exp`, `log`, `abs`, `tanh`, `sigmoid`,
  `clamp`, `argmax`, `argmin`, `toArray`, `toList` and `concat`. `print` shows a
  bounded form of a large tensor, and `text()` stays exact.
- `@property` functions run generated cases from a seed you can replay.
  `kestrel bench` runs `@bench` functions and reports median, mean, p90 and
  spread, and compares against a saved baseline.
- The numerical modules are now `std.numeric.linalg`, `std.numeric.stats` and
  `std.numeric.prob`. `numeric.stats` answers for a tensor or a `List[double]`,
  and `std.statistics` is gone. Importing an old name reports the replacement.
- `std.graph` adds traversals, shortest paths, Dijkstra, topological order and
  components, plus heuristic search: `aStar`, `weightedAStar`,
  `greedyBestFirst` and AND/OR planning with search statistics.
- `std.math.symbolic` builds, differentiates, simplifies and evaluates
  expression trees, and `std.math.dual` gives forward-mode derivatives of
  ordinary functions.
- New modules: `std.image` (PNG decode and encode, resize, crop, greyscale and
  tensors), `std.tokenizer` (byte-pair encoding), `std.binary` (fixed-width
  numbers, floats, varints and text over `Bytes`), `std.numeric.ode`
  (Runge-Kutta, adaptive Dormand-Prince, systems and event stops), `std.str.text`
  (edit distance, n-grams and tf.idf) and `std.kesdas.sql` (a SELECT engine over
  a frame).
- `std.ml` adds decision trees, random forest classifiers and regressors with
  feature importance, calibration curves, split conformal prediction and
  Metropolis chains.
- `std.encoding` adds percent escapes, HMAC-SHA256 and UUID v4 and v7.
- `std.kesnet` adds learning-rate schedules, gradient clipping, early stopping,
  a `Trainer`, and checkpoints that carry optimizer state.
- `kestrel lsp` is a language server over stdio with diagnostics, hover,
  completion, formatting and document symbols, for any editor.
- The VS Code extension, version 0.6.0, uses the language server, carries
  metadata for every new module, highlights the attribute forms and `when`, and
  ships snippets for `@property` and `@bench`.
- `when target.os == "macos" { ... } else { ... }` selects code at check time
  from the host's `os`, `arch`, `family` and `pointerWidth`. Both branches
  type-check, proofs included, and code generation emits one.
- `fs.resource("assets/icons/home.svg")` checks the path against the package at
  check time, and `kestrel build --manifest FILE` writes the list packagers
  copy. A `Resource` gives its declared path, a resolution beside the running
  executable, and an existence test. `kestrel run` resolves from the package.
- C headers contribute their enum constants and integer macros, and a
  pointer-sized typedef becomes a named handle. An `Int` where a handle is
  declared is refused with `E_C_HANDLE`.
- A top-level function converts to a C function pointer, so a header's callback
  parameter works: `unsafe { kui_app_set_key_handler(app, onKey) }`. A lambda or
  a closure is refused by name.
- The compiler reports 0.4.0.

## 0.3.1 - 2026-11-23

- When Windows Smart App Control blocks a program Kestrel built, `kestrel run`,
  `kestrel test` and `kestrel session` say what blocked it and how to allow it,
  instead of passing on the bare error 4551. The Windows installer finishes the
  install and explains the block instead of stopping, and it recognizes the bare
  error that 0.3.0 prints.
- The README and the install guide tell Windows users to check Smart App Control
  before they install, and give two ways around it: WSL, or turning it off.
- The install guide has an Upgrade section with the command for each install
  method.
- The compiler reports 0.3.1.

## 0.3.0 - 2026-11-22

- The Windows installer ships CPython 3.13, so Python interop needs no separate
  install. It appends the bundled folder to `PATH`, and a source build still
  takes a python.org CPython.
- Homebrew installs the bash, zsh and fish completion scripts.
- The compiler reports 0.3.0.

## 0.2.0 - 2026-11-21

- `kestrel fmt` formats `.kes` source in place. It works from the token stream,
  so comments, literals and the written form of `x++`, `x += 1` and grouped
  parameters survive. A second run produces the same bytes.
- The style is four spaces and 100 columns. Long calls, lists, parameters and
  match arms go one item per line with a trailing comma. Binary expressions
  break after the loosest operator first. Imports sort within a run and their
  names sort inside `{...}`.
- `--check` reports files that need formatting and exits 1. `--diff` prints a
  unified diff. `--stdin` formats an unsaved buffer.
- The VS Code extension registers a formatting provider, so
  `editor.formatOnSave` works. It runs the compiler with `fmt --stdin`.
- CI checks every tracked `.kes` file with `kestrel fmt --check`.
- `kestrel completions bash|zsh|fish` prints a shell completion script.
- `kestrel new NAME` scaffolds a package: `kestrel.project`, an entry point, a
  module and a test that passes on the first run. `--lib` writes the module and
  test without an entry point; `--git` starts a repository.
- A Packages page documents the project file, dependencies, tests and the
  scaffold command.
- `kestrel doctor` diagnoses an installation: the compiler's version and
  commit, the platform and install layout, Clang, LAPACK, Z3, `PATH` shadowing,
  the package cache, `kestrel.lock` and the VS Code extension. It prints a fix
  next to each problem, takes `--json`, and exits with 1 when a required check
  fails. Its only write is one temporary file in the package cache.
- `kestrel session` loads project C files on Windows, with the bundled Clang
  and with Clang for MSVC.
- Python interop works on Windows in `kestrel run`, `kestrel build` and
  `kestrel session`. Kestrel embeds the CPython that `KESTREL_PYTHON` names, or
  else the first usable one of `python.exe` on `PATH` and `py -3`.
- The compiler reports version 0.2.0.

## 0.1.3 - 2026-11-21

- Windows is supported. One PowerShell command installs the compiler with its
  own Clang, OpenBLAS and Z3, so Visual Studio is not needed.
- Linux is supported, and CI runs the full suite on macOS, Linux and Windows.
- Homebrew installs a prebuilt binary with Z3; on Linux it also brings Clang
  and OpenBLAS.
- Releases ship macOS and Linux tarballs, a complete Windows zip,
  `install.ps1` and `SHA256SUMS`.
- `BCEWithLogitsLoss.backward()` no longer writes past its gradient buffer,
  and every logit now receives its gradient.
- `dyn Iterable` loops over class items no longer depend on C argument order.
- Matrix products are correct without a BLAS library.
- `cbrt` prints the same digits on every platform, and NaN prints as `nan`.
- A leading byte-order mark in a file or in piped input is ignored.
- C `long` is 32 bits on Windows, and Clang's built-in `__size_t` maps to
  `CUInt64`.
- The VS Code extension, version 0.4.5, finds a compiler in the installers'
  default folders when the editor's `PATH` does not name it.
- The complete standard library reference, one page per module under
  `docs/std/`, published as a documentation site.
- Complete member references for the data, plotting and learning libraries
  (`std.kesdas`, `std.kesplot`, `std.kesnet`, `std.ml`), every signature and
  argument included.

## 0.1.2 - 2026-11-20

- The VS Code extension is published as `kestrel-lang.kestrel-language`,
  version 0.4.4, with a rewritten listing page.
- The compiler reports version 0.1.2.

## 0.1.1 - 2026-11-20

- Homebrew tap: `brew install GeronimoCastano/kestrel/kestrel`.
- The extension ships as a VSIX on the releases page.
- `SYNTAX.md` published as the language manual.
- README rewritten with screenshots and a tour.

## 0.1.0 - 2026-11-19

First public release: the compiler, the standard library, the checked
mathematics library, the VS Code extension and the manual.
