//! std.process.start and std.fs.watch: programs that run beside this one, and folders that change.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

fn start(files: &[(&str, &str)]) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    for (name, source) in files {
        std::fs::write(directory.path().join(name), source).unwrap();
    }
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", files[0].0])
        .current_dir(directory.path())
        .output()
        .unwrap()
}
fn prints(files: &[(&str, &str)], expected: &str) {
    let output = start(files);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.replace("\r\n", "\n"), expected, "{errors}");
}

/// A compiled program that starts itself runs the same on every system.
#[test]
fn a_program_runs_beside_this_one() {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let source = directory.path().join("main.kes");
    std::fs::write(
        &source,
        r####"import std.{fs, io, process}
if process.args.contains("child") {
    print(process.env("KEY") ?? "none")
    let mut going := true
    while going {
        match io.input("") {
            Error(_) => { going = false },
            line => { print(f"<{line}>") },
        }
    }
    process.exit(3)
}
let me := process.env("PROGRAM") ?? ""
let child := process.start([me, "child"], env = Map("KEY" => "a=b"))?
print(child.write("one\ntwo\n"))
let lines : Array[String] = Array.empty()
while lines.length() < 3 {
    let _ := child.waitForOutput(5.0)
    let mut more := true
    while more { match child.readLine() { Some(line) => { lines.append(line) }, None => { more = false } } }
}
print(lines, child.isRunning(), child.exitCode())
child.closeInput()
print(child.wait(), child.isRunning(), child.write("x"))
let other := process.start([me, "child"], cwd = fs.tempDir()?)?
other.stop()
print(other.wait() != 0)
print(process.start([]).isError(), process.start(["no-such-program-here"]).isError())
"####,
    )
    .unwrap();
    let program = directory
        .path()
        .join(format!("main{}", std::env::consts::EXE_SUFFIX));
    let built = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&program)
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&built.stderr);
    assert!(built.status.success(), "{errors}");
    let output = Command::new(&program)
        .env("PROGRAM", &program)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
        "true\n[a=b, <one>, <two>] true None\n3 false false\ntrue\ntrue true\n",
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn output_arrives_in_whole_characters_lines_and_parts() {
    prints(
        &[(
            "main.kes",
            r####"import std.{process, time}
let cat := process.start(["cat"])?
cat.write("héllo\nwor")
cat.waitForOutput(2.0)
print(cat.readLine(), cat.readLine(), cat.isRunning(), cat.exitCode())
cat.write("ld\nabc")
cat.waitForOutput(2.0)
print(cat.readLine(), cat.readText(3))
cat.write("tail"); cat.closeInput()
print(cat.wait(), cat.isRunning(), cat.readLine(), cat.readLine(), cat.isRunning(), cat.exitCode(), cat.write("x"))
let sh := process.start(["sh", "-c", "pwd; echo $KEY; echo bad >&2; exit 3"], cwd = "/", env = Map("KEY" => "v=1"), errors = process.Errors.Merge)?
print(sh.wait(), sh.read())
print(match process.start(["no-such-program"]) { Error(e) => e.message(), _ => "?" })
print(match process.start(["ls"], cwd = "/nowhere") { Error(e) => e.message(), _ => "?" })
let big := process.start(["sh", "-c", "head -c 5000000 /dev/zero | tr '\\0' 'x'"])?
let mut total := 0
while big.isRunning() { let _ := big.waitForOutput(1.0); total += big.read().byteLength() }
print(total, big.exitCode())
let long := process.start(["sh", "-c", "head -c 3000000 /dev/zero | tr '\\0' 'y'; echo; echo z"])?
let mut line : Option[String] = None
while line.isNone() { let _ := long.waitForOutput(1.0); line = long.readLine() }
print((line ?? "").byteLength())
let tty := process.start(["sh", "-c", "tty -s && stty size; read x; echo got $x; stty size; sleep 60"], terminal = Some((90, 30)))?
let mut seen := ""
while !seen.contains("30 90") { let _ := tty.waitForOutput(1.0); seen += tty.read() }
tty.resize(100, 40)
tty.write("yes\n")
while !seen.contains("40 100") { let _ := tty.waitForOutput(1.0); seen += tty.read() }
print(seen.split("\r\n"))
time.sleep(0.2)
print(tty.foreground() != "")
tty.stop()
print(tty.wait())
let bad := process.start(["printf", "a\\377b\\303"])?
let _ := bad.wait()
print(bad.read())
let slow := process.start(["sleep", "60"])?
print(slow.waitForOutput(0.05)); slow.kill(); print(slow.wait())
"####,
        )],
        r####"Some(héllo) None true None
Some(world) Some(abc)
0 true Some(tail) None false Some(0) false
3 /
v=1
bad

Cannot run command: No such file or directory
Cannot run command: No such file or directory
5000000 Some(0)
3000000
[30 90, yes, got yes, 40 100, ]
true
129
a�b
false
137
"####,
    );
}

#[test]
fn a_watcher_tells_which_files_changed() {
    prints(
        &[(
            "main.kes",
            r####"import std.{fs, time}
let dir := fs.tempDir()?
fs.createDirs(dir + "/sub")?
let w := fs.watch([dir])?
time.sleep(0.3); let _ := w.changes()
fs.writeFile(dir + "/a.txt", "1")?
fs.createDirs(dir + "/new/deep")?
time.sleep(0.3)
fs.writeFile(dir + "/new/deep/b.txt", "1")?
time.sleep(0.4)
print([p.replace(dir, "") for p in w.changes()].sorted())
let one := fs.watch([dir + "/a.txt"])?
time.sleep(0.2); let _ := one.changes()
fs.writeFile(dir + "/c.txt", "1")?; fs.writeFile(dir + "/a.txt", "2")?
print(one.waitForChange(3.0)); time.sleep(0.2)
print([p.replace(dir, "") for p in one.changes()]); one.stop(); one.stop()
print(match fs.watch(["/nowhere"]) { Error(e) => e.message(), _ => "?" })
print([(e.name, e.isDir, e.isLink) for e in fs.entries(dir)?])
let age := time.now() - fs.modified(dir + "/a.txt")?
print(age >= -0.01 && age < 5.0, fs.modified("/nowhere").isError(), fs.realPath("/nowhere").isError())
"####,
        )],
        r####"[/a.txt, /new, /new/deep, /new/deep/b.txt]
true
[/a.txt]
Cannot watch /nowhere: No such file or directory
[(a.txt, false, false), (c.txt, false, false), (new, true, false), (sub, true, false)]
true true true
"####,
    );
}

/// C code hands text over as a pointer.
#[test]
fn text_and_bytes_come_from_a_pointer() {
    prints(
        &[
            (
                "main.kes",
                r####"boundary
import c "t.h"
print(unsafe { t_name().readText() }, unsafe { t_name().readText(3) }, unsafe { t_bad().readText() }, unsafe { t_none().readText() } == "")
print(unsafe { t_name().readBytes(3) }.toList())
"####,
            ),
            (
                "t.h",
                r####"#include <stdint.h>
#include <stddef.h>
static inline const char *t_name(void) { return "h\xc3\xa9llo"; }
static inline const char *t_bad(void) { return "a\xff" "b"; }
static inline const char *t_none(void) { return NULL; }
"####,
            ),
        ],
        "héllo hé a\u{fffd}b true\n[104, 195, 169]\n",
    );
    let output = start(&[
        (
            "main.kes",
            r####"boundary
import c "t.h"
let p := unsafe { t_name() }
print(p.readText())
"####,
        ),
        (
            "t.h",
            r####"#include <stdint.h>
#include <stddef.h>
static inline const char *t_name(void) { return "h\xc3\xa9llo"; }
static inline const char *t_bad(void) { return "a\xff" "b"; }
static inline const char *t_none(void) { return NULL; }
"####,
        ),
    ]);
    assert!(String::from_utf8_lossy(&output.stderr).contains("E_UNSAFE_CALL"));
}
