# std.c

Call C. The compiler reads a header, brings its function signatures into scope,
and every call sits inside an `unsafe` block so the risk is visible. Only a file
that starts with `boundary` may write C. Other files call the functions a boundary
file provides; see [Boundary files](#boundary-files).

```kestrel
boundary
import c "math.h"

let root := unsafe { sqrt(2.0) }
print(root)              // 1.4142135623730951
```

## Boundary files

A file that starts with `boundary` is the only file that may write C: `import c`,
`import trusted`, `unsafe` and `handle`. Any other file that writes one of them
reports `E_BOUNDARY_ONLY`. Application code calls the Kestrel functions that a
boundary file provides, so the C stays in one place.

In `kit.kes`:

```kestrel
boundary
import c "arrays.h"

public function sum(values : Array[double]) : double with Effects = unsafe { arr_sum(values) }
```

In `app.kes`:

```kestrel
import kit.{sum}

print(sum([1.5, 2.5, 4.0].toArray()))   // 8.0
```

The C names of a boundary file stay in that file. `app.kes` cannot call `arr_sum`,
because a direct call writes `unsafe`, and only `kit.kes` may write it.

## Foreign imports

`import c "header.h"` reads the header and adds what it declares. The header must
be findable by the C compiler that builds the program; use a system header or a
path relative to the package. Only a boundary file may write the import.

```kestrel
boundary
import std.c.{CUInt64}
import c "stdlib.h"

function allocate() : void or Error with Effects {
    let memory := unsafe { malloc(CUInt64(64)?) }
    if memory.isNull() {
        return RuntimeError.Io("allocation failed")
    }
    unsafe { free(memory) }
}
```

## Constants

An enum constant and an object-like macro that holds one whole number become
`Int` constants, in the same scope as the header's functions. The header below
declares both.

```c
/* kui.h */
enum KuiKind { KIND_COLUMN = 1, KIND_ROW, KIND_BOX = 7 };

#define KUI_MASK 0x2A
#define KUI_STEP 3UL
#define KUI_VERSION "0.1.0"
#define KUI_ADD(a, b) ((a) + (b))
```

```kestrel
boundary
import c "kui.h"

print(KIND_COLUMN)   // 1
print(KIND_ROW)      // 2
print(KIND_BOX)      // 7
print(KUI_MASK)      // 42
print(KUI_STEP)      // 3
print(KIND_BOX + KUI_STEP)   // 10
```

A constant can be a pattern: `match kind { KIND_ROW => "row", _ => "other" }`.

- The compiler imports a macro when its body is one integer literal, with an
  optional sign and the usual `U` and `L` suffixes.
- The compiler skips function-like macros, string macros, and macros whose body is
  an expression. `KUI_VERSION`, `KUI_ADD(1, 2)` and `KUI_BODY (1 + 2)` stay
  unknown names, and importing the header is not an error.
- The compiler skips a number that does not fit `Int`, such as
  `0xFFFFFFFFFFFFFFFFULL`; read it through a C function that returns a `CUInt64`
  or a text buffer.
- Two headers that define the same constant with the same value are one import,
  as two identical function declarations are. Two different values report
  `E_DUPLICATE_IMPORT`.

## Handles

A header typedef that names an opaque resource becomes a type of its own. The
target must be a pointer, or `int64_t` or `uint64_t`.

```c
/* kui.h */
typedef int64_t KuiApp;
typedef struct KuiNode *KuiNode;

KuiApp kui_app_create(const char *title);
KuiNode kui_node_new(int64_t tag);
int64_t kui_node_tag(struct KuiNode *node);
```

```kestrel
boundary
import std.c.{CInt64}
import c "kui.h"

function tagOf(node : KuiNode) : Int with Effects = unsafe { kui_node_tag(node).toInt() }

let app := unsafe { kui_app_create("demo") }
print(app.toInt())            // 41
let node := unsafe { kui_node_new(CInt64(9)?) }
print(tagOf(node))            // 9
let copy := node
print(copy == node)           // true
let second := unsafe { kui_node_new(CInt64(9)?) }
print(node == second)         // false, two allocations
print(node != second)         // true
```

- A handle value comes from a header function. There is no handle literal and no
  arithmetic on one.
- `==` and `!=` compare two handles of the same type. Comparing handles of
  different types reports `E_EQUALITY_TYPE`.
- `.toInt()` returns the number inside the handle as an `Int`. It is the escape
  hatch for a null test (`handle.toInt() == 0`) and for logging; the handle itself
  does not become text.
- An `Int` never stands in for a handle, and a handle never stands in for an
  `Int`. Both directions report `E_C_HANDLE` with the type and the header:

```
error[E_C_HANDLE]: An Int cannot stand in for the handle `KuiApp` from `kui.h`.
```

- A typedef to a narrower number, such as `typedef uint32_t Flags;`, keeps its
  scalar boundary type; it is not a handle.
- The runtime representation does not change: an integer handle is still an
  `int64_t` or `uint64_t`, and a pointer handle is still an address.

## Callbacks

A header parameter or result that is a function pointer is a callable C type, and
a function-pointer typedef names it:

```c
/* callback.h */
typedef int64_t KuiApp;
typedef int (*Cb)(int);
typedef void (*KuiKeyHandler)(KuiApp app, int key);

KuiApp kui_app_create(const char *title);
void kui_app_set_key_handler(KuiApp app, KuiKeyHandler handler);
void kui_app_press(KuiApp app, int key);
int apply(Cb callback, int x);
int double_value(int value);
```

```kestrel
boundary
import std.c.{CInt32}
import c "callback.h"

function doubled(value : CInt32) : CInt32 with Effects = unsafe { double_value(value) }
print(unsafe { apply(doubled, 21) })      // 42

function onKey(app : KuiApp, key : CInt32) : void with Effects {
    print(key.toInt())
}
let app := unsafe { kui_app_create("demo") }
unsafe { kui_app_set_key_handler(app, onKey) }
unsafe { kui_app_press(app, 65) }
```

```
42
65
```

- Inside `unsafe`, a top-level function's name converts to a callback parameter
  when the signature matches exactly: the same number of parameters, boundary
  types only (the std.c numbers and the header's opaque handles), and the same
  result, `void` included. The function may declare `with Effects`.
- A lambda, a closure, a method, or a binding that holds a function reports
  `E_CALLBACK_VALUE`. A different number of parameters, a different parameter
  type, or a different result reports `E_CALLBACK_SIGNATURE` and names the first
  difference and both types:

```
error[E_CALLBACK_SIGNATURE]: Parameter 1 of `doubled` is `Int`, but the callback `Cb` takes `CInt32`.
```

- A Kestrel function may declare a callback typedef as a parameter and forward
  the value to C. The value stays on the C side; Kestrel does not call it.
- A top-level function captures nothing, so C may keep the pointer and call it
  whenever it likes.
- The generated C passes the function's address when its signature is spelled
  exactly like the header's. Otherwise the compiler writes one static wrapper
  per (function, callback type) with the header's signature, however often the
  pair is passed.
- A callback body works on boundary values. C numbers have no arithmetic in
  Kestrel: to compute, call another C function, or convert with `.toInt()` and
  build a number with its checked conversion.
- A function pointer whose parameters or result have no boundary type keeps the
  `E_INTEROP_TYPE` refusal, naming the part that cannot cross.

## Arrays

A header parameter `const T *` followed by an integer count is one parameter of
type `Array[T]`. `T` is `double`, `int64_t` (`Int`) or `_Bool` (`Bool`). The count
leaves the Kestrel signature. The call passes the items, then their length.

Bytes cross in the same way. `const uint8_t *` or `const unsigned char *` with a count after it
is one parameter of type `Bytes`, and C reads them where they are, without a copy. They
are only there during the call, and no NUL follows them.

```c
/* arrays.h */
double arr_sum(const double *values, int count);
```

```kestrel
boundary
import c "arrays.h"

function sum(values : Array[double]) : double with Effects = unsafe { arr_sum(values) }
print(sum([1.5, 2.5, 4.0].toArray()))   // 8.0
```

- Passing the count is an error. `arr_sum(values, 3)` reports `E_CALL_ARGUMENTS`.
- The element type must match. An `Array[Int]` where the header takes
  `const double *` reports `E_TYPE`.
- A `const T *` without a count keeps its own type.
- Any `const T *` followed by an integer parameter is read as an array, even when
  the two are unrelated. Write a C wrapper for a header that pairs them differently.

## Declared handles

A boundary file declares an opaque value with `handle Name : double`. The boundary
makes it with `Name(value)`, and no other file may. Other files receive the handle
through an import. They pass it to functions, compare it with `==` and `!=`, and
read its number with `toDouble()`.

In `kit.kes`:

```kestrel
boundary
public handle AppRef : double
public function make(x : double) : AppRef = AppRef(x)
public function value(app : AppRef) : double = app.toDouble()
```

In `app.kes`:

```kestrel
import kit.{AppRef, make, value}

let a := make(2.5)
print(value(a))           // 2.5
print(a == make(2.5))     // true
```

- `public` exports the handle. Without it an import reports `E_PRIVATE_IMPORT`.
  `package` exports it to the files in its folder.
- The representation must be `double`. Another representation reports
  `E_HANDLE_REPRESENTATION`.
- `toInt()` does not apply to a `double` handle. The call reports `E_UNKNOWN_MEMBER`.
- Outside a `handle` declaration, `handle` is an ordinary name: `let handle := 3`
  is valid.

## The types

| Name | Meaning |
|---|---|
| `std.c.CPointer[T]` | A mutable pointer to `T`. |
| `std.c.CConstPointer[T]` | A pointer that cannot be written through. |
| `std.c.CVoid` | `void`. |
| `std.c.CInt`, `CUInt`, `CLong`, `CULong`, `CInt64`, `CUInt64`, `CSize`, `CUChar`, `CChar`, ... | The C integer types. |

The exact widths come from the C compiler, so a `CLong` is 64 bits on macOS and
Linux and 32 bits on Windows.

## Text from C

A pointer to `char`, `signed char` or `unsigned char` gives its bytes as text:

```kestrel
boundary
import c "stdlib.h"

print(unsafe { getenv("HOME").readText() })      // up to the NUL
print(unsafe { getenv("HOME").readText(4) })     // four bytes
print(unsafe { getenv("HOME").readBytes(4) }.toHex())
```

U+FFFD stands for each byte that is not UTF-8 text. A pointer that is NULL gives an empty text. In the
other direction, a `String` that holds a NUL reaches C with U+FFFD in its place, because C would stop there.

## Safety

- Only a boundary file writes `unsafe`, `import c`, `import trusted` or `handle`.
- Every C call and every dereference goes inside `unsafe { ... }`.
- A pointer has `isNull()`; there is no automatic check when it is used.
- `readText`, `readText(length)` and `readBytes(length)` copy what C left behind a pointer.
  The compiler cannot check the length.
- Memory returned by `malloc` is freed with `free`; the compiler does not track
  it.

## Notes

- A header that the compiler cannot find is an import error that names the header.
- A C function may be declared but not linked; the link step then reports the
  missing symbol and suggests `--link`, as in `--link m`.
- Passing a Kestrel struct to C requires the struct to have a C layout, which the
  language does not promise; pass primitive pointers instead.
- A signature the boundary cannot express is reported as `E_INTEROP_TYPE`, naming
  the function and the reason. Struct fields that are typedefs, function pointers
  with a part that has no boundary type, and variadic functions are not carried
  yet; write a fixed-signature C wrapper for those.
