//! Files that ship beside a program's executable.
//!
//! A path written in `fs.resource("...")` is read while the program compiles, so
//! a misspelling is a diagnostic instead of a missing file on a user's machine.
//! The executable finds the file through its own folder, never through the
//! working directory, and the same sorted list goes into the manifest that
//! packagers read.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// What a resource path may look like. Every refusal carries it as the hint.
pub const HINT: &str = "Write a relative path with forward slashes, as in \"assets/icons/home.svg\": no drive letter, no leading slash, and no `..` or empty segment.";

/// A declared path that is not in the allowed form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidPath {
    /// The byte range within the path to highlight. `None` keeps the whole literal.
    pub range: Option<(usize, usize)>,
    pub message: String,
}

/// Checks the declared form of a resource path without touching the disk.
///
/// The form is a relative path with forward slashes: no drive or UNC prefix, no
/// leading slash, no `..` segment and no empty segment.
pub fn validate(path: &str) -> Result<(), InvalidPath> {
    let invalid = |range, message: &str| {
        Err(InvalidPath {
            range,
            message: message.to_owned(),
        })
    };
    if path.is_empty() {
        return invalid(None, "A resource path cannot be empty.");
    }
    if let Some(start) = path.find('\\') {
        let end = path[start..]
            .find('/')
            .map(|offset| start + offset)
            .unwrap_or(path.len());
        return invalid(
            Some((start, end)),
            "A resource path uses forward slashes, not backslashes.",
        );
    }
    // A leading slash covers both an absolute POSIX path and a UNC prefix.
    if path.starts_with('/') {
        return invalid(
            Some((0, 1)),
            "A resource path is relative to the package folder, so it cannot start with `/`.",
        );
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return invalid(
            Some((0, 2)),
            "A resource path is relative to the package folder, so it cannot name a drive.",
        );
    }
    let mut start = 0;
    for segment in path.split('/') {
        let end = start + segment.len();
        if segment == ".." {
            return invalid(
                Some((start, end)),
                "A resource path cannot leave the package folder with `..`.",
            );
        }
        if segment.is_empty() {
            return invalid(
                Some((start, end)),
                "A resource path has no empty segment, so it cannot start or end with `/` or contain `//`.",
            );
        }
        start = end + 1;
    }
    Ok(())
}

/// Whether `path`, relative to `root`, names a file.
pub fn exists(root: &Path, path: &str) -> bool {
    root.join(path).is_file()
}

/// The package folder a source file belongs to: the nearest folder that holds
/// `kestrel.project`, or the file's own folder when there is no project file.
pub fn package_root(file: &Path) -> std::path::PathBuf {
    let folder = file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    package_folder(folder)
}

/// The folder that the imports of `file` start from when nobody names one: `folder` when it
/// is a package, else the nearest package above the file, else `folder`. So a file checks the
/// same from its own package and from a folder that holds several packages.
pub fn import_root(file: &Path, folder: &Path) -> std::path::PathBuf {
    let is_package = |root: &Path| root.join(crate::modules::PROJECT_FILE).is_file();
    if is_package(folder) {
        return folder.to_owned();
    }
    let package = package_root(file);
    if is_package(&package) {
        package
    } else {
        folder.to_owned()
    }
}

/// [`package_root`] for a folder rather than a file.
pub(crate) fn package_folder(folder: &Path) -> std::path::PathBuf {
    let mut current = folder.to_owned();
    loop {
        if current.join(crate::modules::PROJECT_FILE).is_file() {
            return current;
        }
        match current.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => current = parent.to_owned(),
            _ => return folder.to_owned(),
        }
    }
}

/// The name of the package `file` belongs to, when it belongs to one.
pub fn package_name(file: &Path) -> Option<String> {
    crate::modules::read_package(&package_root(file))
        .ok()
        .flatten()
        .map(|package| package.name)
}

/// The manifest text packagers read: the files beside C headers, for every platform, that
/// implement what the program calls; the package name or null; and the sorted,
/// deduplicated resource paths.
pub fn manifest(package: Option<&str>, resources: &[String], native: &[PathBuf]) -> String {
    let mut object = serde_json::Map::new();
    object.insert(
        "native".into(),
        native
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
    );
    object.insert(
        "package".into(),
        package.map_or(serde_json::Value::Null, serde_json::Value::from),
    );
    object.insert(
        "resources".into(),
        serde_json::Value::Array(
            resources
                .iter()
                .map(|path| serde_json::Value::from(path.as_str()))
                .collect(),
        ),
    );
    let mut text = serde_json::Value::Object(object).to_string();
    text.push('\n');
    text
}

/// Writes [`manifest`] to `path`.
pub fn write_manifest(
    path: &Path,
    package: Option<&str>,
    resources: &[String],
    native: &[PathBuf],
) -> Result<(), String> {
    fs::write(path, manifest(package, resources, native))
        .map_err(|error| format!("Cannot write {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{InvalidPath, manifest, validate};

    fn refused(path: &str) -> InvalidPath {
        validate(path).expect_err(path)
    }

    #[test]
    fn a_resource_path_is_relative_and_uses_forward_slashes() {
        for path in ["a.png", "assets/icons/home.svg", "a/b/c.bin", "./a"] {
            assert!(validate(path).is_ok(), "{path}");
        }
        assert!(
            refused("/etc/passwd")
                .message
                .contains("cannot start with `/`")
        );
        assert!(refused("//server/share/a.png").message.contains('/'));
        assert!(refused("C:/a.png").message.contains("drive"));
        assert!(refused("c:/a.png").message.contains("drive"));
        assert!(
            refused(r"assets\icons\home.svg")
                .message
                .contains("forward slashes")
        );
        assert!(refused("a/../b.png").message.contains("`..`"));
        assert!(refused("../b.png").message.contains("`..`"));
        assert!(refused("").message.contains("empty"));
        assert!(refused("a//b.png").message.contains("empty segment"));
        assert!(refused("assets/").message.contains("empty segment"));
    }

    #[test]
    fn a_refusal_points_at_the_segment_it_reports() {
        let path = "assets/../secret.txt";
        let found = refused(path);
        let (start, end) = found.range.expect("a segment range");
        assert_eq!(&path[start..end], "..");
        assert_eq!(found.range, Some((7, 9)));
    }

    #[test]
    fn the_manifest_is_sorted_compact_json_with_a_trailing_newline() {
        let resources = vec!["a/b.png".to_owned(), "z.txt".to_owned()];
        assert_eq!(
            manifest(Some("demo"), &resources, &["lib/a.m".into()]),
            "{\"native\":[\"lib/a.m\"],\"package\":\"demo\",\"resources\":[\"a/b.png\",\"z.txt\"]}\n"
        );
        assert_eq!(
            manifest(None, &[], &[]),
            "{\"native\":[],\"package\":null,\"resources\":[]}\n"
        );
    }
}
