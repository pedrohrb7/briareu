//! Folders Briareu never makes a first commit in (rule 59): the user's home folder and every
//! folder above it (`/home`, `/Users`, `C:\Users`), the root of the filesystem and the root of a
//! drive. Decided on the canonical path with a stat
//! each, no git call.

use std::path::Path;

/// Why a folder is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Protected {
    Home,
    FilesystemRoot,
    DriveRoot,
}

/// The decision, with the home folder and the device of a path injected.
///
/// A mount point (on Unix, a folder whose device differs from its parent's) counts as the root
/// of a drive, so a project folder that is itself a mount point is refused (decided by the
/// user on 2026-11-15). A folder that contains the home folder is reported as [`Protected::Home`].
///
/// Windows volume mount points (a folder that is the root of another volume) are not detected
/// yet: telling them apart needs `GetVolumePathNameW`, which needs a dependency and `unsafe`
/// (forbidden workspace-wide). Drive and share roots are recognized by their path.
pub(crate) fn protected(
    path: &Path,
    home: Option<&Path>,
    device: &dyn Fn(&Path) -> Option<u64>,
) -> Option<Protected> {
    if is_windows_drive_root(&path.to_string_lossy()) {
        return Some(Protected::DriveRoot);
    }
    let Some(parent) = path.parent() else {
        return Some(Protected::FilesystemRoot);
    };
    // `starts_with` compares whole components: the home folder itself and any ancestor of it.
    if home.is_some_and(|home| home.starts_with(path)) {
        return Some(Protected::Home);
    }
    match (device(path), device(parent)) {
        (Some(here), Some(above)) if here != above => Some(Protected::DriveRoot),
        _ => None,
    }
}

#[cfg(unix)]
pub(super) fn device_of(path: &Path) -> Option<u64> {
    std::os::unix::fs::MetadataExt::dev(&std::fs::metadata(path).ok()?).into()
}

#[cfg(not(unix))]
pub(super) fn device_of(_path: &Path) -> Option<u64> {
    None
}

/// Whether `path` is only a Windows prefix and a root: `C:\`, `\\server\share\`, and their
/// `\\?\` forms. Pure path logic, so it runs on every platform.
pub(crate) fn is_windows_drive_root(path: &str) -> bool {
    let path = path.replace('/', "\\");
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return is_share(rest);
    }
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        return is_drive(rest);
    }
    if let Some(rest) = path.strip_prefix(r"\\") {
        return is_share(rest);
    }
    is_drive(&path)
}

/// `X:` followed by one or more separators and nothing else.
fn is_drive(text: &str) -> bool {
    let mut chars = text.chars();
    let (Some(letter), Some(':')) = (chars.next(), chars.next()) else {
        return false;
    };
    let rest = chars.as_str();
    letter.is_ascii_alphabetic() && !rest.is_empty() && rest.chars().all(|c| c == '\\')
}

/// `server\share`, with trailing separators allowed and nothing below.
fn is_share(text: &str) -> bool {
    let parts: Vec<&str> = text.trim_end_matches('\\').split('\\').collect();
    parts.len() == 2 && parts.iter().all(|part| !part.is_empty())
}
