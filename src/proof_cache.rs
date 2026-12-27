//! Remembers which files' proofs already checked, so that importing a library
//! does not prove it again.
//!
//! A mark is a small file named after everything the check depended on: the
//! text of the file and of all it imports. Marks lie in the user's cache folder,
//! in a folder for this build of the compiler, and never in a project, so a
//! repository cannot bring its own. The file named on a command line is always
//! proved, and `kestrel check --trusted` proves its imports too.
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::{Duration, SystemTime},
};

/// How long the marks of another build of the compiler stay.
const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);

static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Turns the cache on for this process. Without this call every proof is checked.
pub fn enable() {
    FOLDER.get_or_init(|| {
        let packages = crate::package_lock::cache_root().ok()?;
        folder(&packages.with_file_name("proofs"), &build()?).ok()
    });
}

/// What names this build: a new compiler may read a proof in another way.
fn build() -> Option<String> {
    let file = fs::metadata(std::env::current_exe().ok()?).ok()?;
    let written = file.modified().ok()?;
    let written = written.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    let name = format!(
        "{} {} {}",
        env!("CARGO_PKG_VERSION"),
        file.len(),
        written.as_nanos()
    );
    Some(digest([name.as_bytes()]))
}

fn folder(root: &Path, build: &str) -> io::Result<PathBuf> {
    let own = root.join(build);
    if !own.is_dir() {
        fs::create_dir_all(&own)?;
        for entry in fs::read_dir(root)?.flatten() {
            let old = entry.metadata().and_then(|found| found.modified());
            let old = old.is_ok_and(|time| time.elapsed().is_ok_and(|age| age > KEPT));
            if old && entry.path() != own {
                // Another process may be clearing the same folder.
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
    Ok(own)
}

fn digest<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    format!("{:x}", hasher.finalize())
}

/// The mark for a file: `texts` holds the name and text of the file, then those
/// of all it imports. `None` when the cache is off.
pub(crate) fn mark<'a>(texts: impl IntoIterator<Item = (&'a str, &'a str)>) -> Option<PathBuf> {
    let folder = FOLDER.get()?.as_ref()?;
    let parts = texts
        .into_iter()
        .flat_map(|(name, text)| [name.as_bytes(), text.as_bytes()]);
    Some(folder.join(digest(parts)))
}

/// Marks a file whose proofs checked. `kept` says where the theorems start whose
/// assumptions presuppose something, since that takes long to work out. A cache
/// that cannot be written only costs time.
pub(crate) fn remember(mark: &Path, kept: &[usize]) {
    let lines = kept.iter().map(|start| format!("{start}\n"));
    // Another process, or one after a crash, finds the whole mark or none.
    let part = mark.with_extension(std::process::id().to_string());
    if fs::write(&part, lines.collect::<String>())
        .and_then(|_| fs::rename(&part, mark))
        .is_err()
    {
        let _ = fs::remove_file(&part);
    }
}

/// What `remember` wrote, if this file has a mark.
pub(crate) fn recall(mark: &Path) -> Option<Vec<usize>> {
    let text = fs::read_to_string(mark).ok()?;
    text.lines().map(|line| line.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_depends_on_every_name_and_text() {
        let key = |texts: &[(&str, &str)]| {
            digest(
                texts
                    .iter()
                    .flat_map(|(name, text)| [name.as_bytes(), text.as_bytes()]),
            )
        };
        let whole = key(&[("a", "one"), ("b", "two")]);
        assert_eq!(whole, key(&[("a", "one"), ("b", "two")]));
        assert_ne!(whole, key(&[("a", "one"), ("b", "three")]));
        assert_ne!(whole, key(&[("a", "one"), ("c", "two")]));
        assert_ne!(whole, key(&[("a", "one")]));
        // The parts keep their borders.
        assert_ne!(key(&[("a", "bc")]), key(&[("ab", "c")]));
    }

    #[test]
    fn a_new_build_clears_only_old_folders() {
        let root = std::env::temp_dir().join(format!("kestrel-marks-{}", std::process::id()));
        let first = folder(&root, "first").unwrap();
        let second = folder(&root, "second").unwrap();
        assert!(first.is_dir() && second.is_dir());
        fs::remove_dir_all(root).unwrap();
    }
}
