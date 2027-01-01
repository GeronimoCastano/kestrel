# std.fs

Files and directories. Every call that touches the disk carries `Effects` and
returns `or Error`.

```kestrel
import std.fs

fs.writeFile("notes.txt", "first line\n")?
print(fs.readFile("notes.txt")?)   // first line
```

Paths are plain strings. Use [std.path](path.md) to build them, and pass them
unchanged: this module does no normalisation.

## Reading

### `readFile(path : String) : String or Error`

The whole file as text.

| Argument | Meaning |
|---|---|
| `path : String` | The file to read. |

```kestrel
let text := fs.readFile("README.md")?
```

Text that is not valid UTF-8 is refused. Read the file as bytes instead.

### `readBytes(path : String) : Bytes or Error`

The whole file as raw bytes.

| Argument | Meaning |
|---|---|
| `path : String` | The file to read. |

```kestrel
let bytes := fs.readBytes("logo.png")?
print(bytes.length())
```

### `readBytes(path : String, start : Int, count : Int) : Bytes or Error`

A part of the file: `count` bytes from byte `start` on. The result is shorter when the
file ends before that.

| Argument | Meaning |
|---|---|
| `path : String` | The file to read. |
| `start : Int` | The first byte, counted from 0. |
| `count : Int` | How many bytes to read. |

```kestrel
let size := fs.size("photo.raw")?
let last := fs.readBytes("photo.raw", size - 16, 16)?
```

### `size(path : String) : Int or Error`

The size of the file in bytes.

| Argument | Meaning |
|---|---|
| `path : String` | The file to measure. |

For a file that is too large for the memory, open it and read one line at a time.
`nextLine` gives `None` at the end of the file:

```kestrel
using file := open("access.log")? {
    while let Some(line) := file.nextLine()? {
        if line.contains(" 500 ") { print(line) }
    }
}?
```

## Writing

### `writeFile(path : String, text : String) : void or Error`

Creates the file, or truncates it, then writes the text as UTF-8. The directory
must already exist.

| Argument | Meaning |
|---|---|
| `path : String` | The file to write. |
| `text : String` | The complete new contents. |

```kestrel
fs.writeFile("out.txt", "hello\n")?
```

### `appendFile(path : String, text : String) : void or Error`

Creates the file when it does not exist, then appends the text.

| Argument | Meaning |
|---|---|
| `path : String` | The file to append to. |
| `text : String` | The text to add at the end. |

```kestrel
fs.appendFile("log.txt", "one more line\n")?
```

### `writeBytes(path : String, bytes : Bytes) : void or Error`

Creates the file, or truncates it, then writes raw bytes.

| Argument | Meaning |
|---|---|
| `path : String` | The file to write. |
| `bytes : Bytes` | The bytes to store. |

### `appendBytes(path : String, bytes : Bytes) : void or Error`

Appends raw bytes to the file, creating it when needed.

## Looking around

### `exists(path : String) : Bool`

True when the path exists. Symbolic links are followed, and a path that cannot
be inspected is `false` rather than an error.

| Argument | Meaning |
|---|---|
| `path : String` | The path to test. |

```kestrel
if fs.exists("cache.json") { print("cached") }
```

### `isDir(path : String) : Bool`

True when the path exists and is a directory.

| Argument | Meaning |
|---|---|
| `path : String` | The path to test. |

### `listDir(path : String) : List[String] or Error`

The entry names in the directory, without `.` and `..`, sorted by byte order.
The result holds names, not paths.

| Argument | Meaning |
|---|---|
| `path : String` | The directory to read. |

```kestrel
for (name in fs.listDir("src")?) { print(name) }
```

### `entries(path : String) : List[Entry] or Error`

What a folder holds, sorted by name. An `Entry` has a `name`, `isDir` and `isLink`; for a link, `isDir`
says what it leads to. One look tells all of it, where `listDir` needs an `isDir` for each name.

```kestrel
for (entry in fs.entries(".")?) {
    print(entry.name, entry.isDir)
}
```

### `modified(path : String) : double or Error`

When the file was last written, in seconds since 1970.

### `realPath(path : String) : String or Error`

The absolute path without links, `.` and `..`. The file must exist.

## Watching

### `watch(paths : List[String]) : Watcher or Error`

Watches files and whole folders, with all folders below them.

```kestrel
let watcher := fs.watch(["src"])?
while watcher.waitForChange(60.0) {
    print(watcher.changes())
}
watcher.stop()
```

| Method of `Watcher` | Meaning |
|---|---|
| `changes() : List[String]` | The paths that were made, written, renamed or removed since the last call, each once. |
| `waitForChange(seconds : double) : Bool` | Waits for a change, and answers whether there is one. |
| `stop() : void` | Stops watching. |

Changes may come up to a tenth of a second late and together. After a burst that is too long to keep, the
watched paths stand for all of them, so read those folders again.

## Resources

A resource is a file that ships beside the program's executable: an icon, a
template, a data table. The path is written in the source, so the compiler
checks it while building.

```kestrel
import std.fs

let icon := fs.resource("assets/icons/home.svg")
print(icon.path())      // assets/icons/home.svg
print(icon.resolve()?)  // the absolute path under the resource root
print(icon.exists())
```

The path is relative to the package folder, which is the folder that holds
`kestrel.project`, or the folder of the main source file when the package has
no project file. It uses forward slashes on every platform, with no drive, no
leading slash, no `..` segment and no empty segment. The compiler refuses a
path that breaks a rule or names no file with `E_RESOURCE_PATH`, so the
program cannot be built. The same path written several times counts once.

A resource is looked up under `KESTREL_RESOURCE_ROOT` when that variable names a
folder, and beside the running executable otherwise. The program never reads the
working directory.

`kestrel run` sets `KESTREL_RESOURCE_ROOT` to the package folder, so a
development run finds the files without copying them. A packaged binary normally
leaves the variable unset: the program resolves each path beside its own
executable, which lets the bundle decide where the files live. An empty value
counts as unset. Copy the resource files next to the program for a packaged
binary, or let a packager read the manifest that `kestrel build --manifest FILE`
writes.

### `fs.resource(path : String) : Resource`

Names a file that ships with the program. The argument must be a string
literal; a computed string cannot be checked at compile time.

| Argument | Meaning |
|---|---|
| `path : String` | The file's path, relative to the package folder, with forward slashes. |

```kestrel
let logo := fs.resource("assets/logo.png")
print(logo.path())
```

```text
assets/logo.png
```

### `Resource.path() : String`

The path exactly as it was written in the source.

```kestrel
let logo := fs.resource("assets/logo.png")
print(logo.path())
```

```text
assets/logo.png
```

### `Resource.resolve() : String or Error with Effects`

The absolute path of the file under the resource root: `KESTREL_RESOURCE_ROOT`
when set, else the folder of the running executable. It is an error when the
file is not there.

| Result | Meaning |
|---|---|
| `String` | The absolute path the program can open. |
| `Error` | The file is not under the resource root, or no root can be found. |

```kestrel
let logo := fs.resource("assets/logo.png")
match logo.resolve() {
    RuntimeError.Io(message) => print("missing: " + message),
    _ => print("ready"),
}
```

```text
ready
```

### `Resource.exists() : Bool with Effects`

True when the resolved path names a file. A missing resource is `false`, not an
error.

```kestrel
let logo := fs.resource("assets/logo.png")
if logo.exists() { print("ready") }
```

```text
ready
```

## Changing things

### `createDirs(path : String) : void or Error`

Creates every missing directory along the path. A path whose directories already
exist is not an error.

| Argument | Meaning |
|---|---|
| `path : String` | The directory to create, parents included. |

```kestrel
fs.createDirs("build/reports")?
```

### `remove(path : String) : void or Error`

Removes a file or an empty directory. A directory with entries is refused.

| Argument | Meaning |
|---|---|
| `path : String` | The file or empty directory to remove. |

### `removeAll(path : String) : void or Error`

Removes a file, or a directory with everything in it. Nothing at `path` is no error. A link goes, and what it points
to stays.

| Argument | Meaning |
|---|---|
| `path : String` | What to remove. |

### `rename(from : String, to : String) : void or Error`

Moves or renames. A file at `to` is replaced, in one step when both paths are on the same
disk, so a reader sees the old file or the new one.

| Argument | Meaning |
|---|---|
| `from : String` | The current path. |
| `to : String` | The new path. |

### `copy(from : String, to : String) : void or Error`

Copies the bytes. An existing regular file at `to` is truncated first, and
copying a file onto itself is refused.

| Argument | Meaning |
|---|---|
| `from : String` | The file to read. |
| `to : String` | The file to create or overwrite. |

```kestrel
fs.copy("template.kes", "main.kes")?
```

### `tempDir() : String or Error`

Creates a new empty directory in the system temporary location and returns its
path. Each call creates another directory.

```kestrel
let dir := fs.tempDir()?
fs.writeFile(path.join(dir, "x.txt"), "x")?
```

## Notes

- `writeFile`, `writeBytes` and `copy` truncate; the `append` functions do not.
- `exists` and `isDir` answer with a `Bool` and never fail, so a missing path is
  not an error.
- The directory must exist before a write. Use `createDirs` first when the path
  is not guaranteed.
