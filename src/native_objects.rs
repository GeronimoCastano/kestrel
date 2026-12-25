//! Compiled C that is the same for every program: the image decoder and the runtime library of
//! a session. Each takes seconds to optimize, so the first build keeps the object in the user's
//! cache folder, beside the packages.
use super::{clang_command, compiler_messages, missing_clang};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// How many objects of one name stay, for a few compilers and settings side by side.
const KEPT: usize = 4;

/// The object of `source` with the flags in `command`. Without a cache folder it goes into
/// `folder`.
pub(super) fn object(
    name: &str,
    source: &str,
    mut command: Command,
    folder: &Path,
) -> Result<PathBuf, String> {
    command.args(["-c", "-Wno-unused-command-line-argument"]);
    if !cfg!(windows) {
        // A session links objects into a shared library.
        command.arg("-fPIC");
    }
    let file = format!("{name}-{}.o", key(source, &command)?);
    let cache = crate::package_lock::cache_root()
        .map(|packages| packages.with_file_name("objects"))
        .ok()
        .filter(|cache| fs::create_dir_all(cache).is_ok());
    if let Some(kept) = cache.as_ref().map(|cache| cache.join(&file))
        && kept.is_file()
    {
        return Ok(kept);
    }
    let input = folder.join(format!("{name}.c"));
    let object = folder.join(format!("{name}.o"));
    fs::write(&input, source).map_err(|e| e.to_string())?;
    let output = command
        .arg(&input)
        .arg("-o")
        .arg(&object)
        .output()
        .map_err(|e| missing_clang(&e))?;
    if !output.status.success() {
        return Err(format!(
            "Compiling the {name} runtime failed:\n{}",
            compiler_messages(&output)
        ));
    }
    if let Some(cache) = cache {
        // A build that runs at the same time finds the whole file or none.
        let part = cache.join(format!("{file}.{}", std::process::id()));
        if fs::copy(&object, &part)
            .and_then(|_| fs::rename(&part, cache.join(&file)))
            .is_err()
        {
            let _ = fs::remove_file(&part);
        }
        forget_old(&cache, name);
    }
    Ok(object)
}

/// Everything that the object depends on: the C, the flags and the compiler.
fn key(source: &str, command: &Command) -> Result<String, String> {
    let compiler = clang_command()
        .arg("--version")
        .output()
        .map_err(|e| missing_clang(&e))?;
    let mut key = Sha256::new();
    key.update(source);
    for flag in command.get_args() {
        key.update(flag.as_encoded_bytes());
        key.update([0]);
    }
    key.update(&compiler.stdout);
    key.update(std::env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_default());
    Ok(format!("{:x}", key.finalize()))
}

fn forget_old(cache: &Path, name: &str) {
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    let mut objects: Vec<_> = entries
        .flatten()
        .filter(|entry| {
            let file = entry.file_name().to_string_lossy().into_owned();
            file.starts_with(&format!("{name}-")) && file.ends_with(".o")
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    objects.sort();
    for (_, path) in objects.iter().rev().skip(KEPT) {
        let _ = fs::remove_file(path);
    }
}
