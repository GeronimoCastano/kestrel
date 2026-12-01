# std.c

Call C. The compiler reads a header, brings its function signatures into scope,
and every call sits inside an `unsafe` block so the risk is visible.

```kestrel
import c "math.h"

let root := unsafe { sqrt(2.0) }
print(root)              // 1.4142135623730951
```

## Foreign imports

`import c "header.h"` reads the header and adds what it declares. The header must
be findable by the C compiler that builds the program; use a system header or a
path relative to the package.

```kestrel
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
import c "kui.h"

print(KIND_COLUMN)   // 1
print(KIND_ROW)      // 2
print(KIND_BOX)      // 7
print(KUI_MASK)      // 42
print(KUI_STEP)      // 3
print(KIND_BOX + KUI_STEP)   // 10
```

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

## The types

| Name | Meaning |
|---|---|
| `std.c.CPointer[T]` | A mutable pointer to `T`. |
| `std.c.CConstPointer[T]` | A pointer that cannot be written through. |
| `std.c.CVoid` | `void`. |
| `std.c.CInt`, `CUInt`, `CLong`, `CULong`, `CInt64`, `CUInt64`, `CSize`, `CUChar`, `CChar`, ... | The C integer types. |

The exact widths come from the C compiler, so a `CLong` is 64 bits on macOS and
Linux and 32 bits on Windows.

## Safety

- Every C call and every dereference goes inside `unsafe { ... }`.
- A pointer has `isNull()`; there is no automatic check when it is used.
- A C string is a pointer to bytes. Converting it to `String` requires a length;
  a pointer does not carry one.
- Memory returned by `malloc` is freed with `free`; the compiler does not track
  it.

## Notes

- A header that the compiler cannot find is an import error that names the header.
- A C function may be declared but not linked; the link step then reports the
  missing symbol and suggests `--link`, as in `--link m`.
- Passing a Kestrel struct to C requires the struct to have a C layout, which the
  language does not promise; pass primitive pointers instead.
- A signature the boundary cannot express is reported as `E_INTEROP_TYPE`, naming
  the function and the reason. Struct fields that are typedefs, function-pointer
  parameters and variadic functions are not carried yet; write a fixed-signature C
  wrapper for those.
