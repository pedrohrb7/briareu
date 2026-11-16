//! What the preview warns about (rule 71, pure): likely secrets, build output, very large
//! files and a very large commit. Matched on the entries only, so an ignored file is never
//! flagged. Names are compared ASCII case-insensitively.

use super::entries::{EntryKind, FileEntry};

/// A blob over this many bytes (50 MiB) is a large file.
pub(crate) const LARGE_FILE_BYTES: u64 = 52_428_800;
/// A commit over this many bytes (1 GiB) is a large commit.
pub(crate) const LARGE_COMMIT_BYTES: u64 = 1_073_741_824;
/// At most this many items go on the wire; `omitted` counts the rest.
pub(crate) const FLAGGED_LIMIT: usize = 1_000;

const BUILD_FOLDERS: [&str; 11] = [
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".venv",
    "venv",
    "__pycache__",
    "coverage",
    ".gradle",
];
const SECRET_EXTENSIONS: [&str; 6] = [".pem", ".key", ".p12", ".pfx", ".jks", ".keystore"];
const SECRET_NAMES: [&str; 12] = [
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".pgpass",
    ".htpasswd",
    ".dockercfg",
    "credentials",
];
const ENV_EXAMPLES: [&str; 3] = [".env.example", ".env.sample", ".env.template"];

/// What a warning is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlagKind {
    Secret,
    BuildOutput,
    LargeFile,
    LargeCommit,
}

/// One warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Flagged {
    pub(crate) kind: FlagKind,
    /// The file or folder; `None` for the large-commit line.
    pub(crate) path: Option<String>,
    pub(crate) files: u32,
    pub(crate) bytes: u64,
}

/// The warnings of `entries`: secrets, build output, large files, then the large-commit line,
/// each group by path, cut at [`FLAGGED_LIMIT`]. The second value counts what was cut.
pub(crate) fn flag(entries: &[FileEntry]) -> (Vec<Flagged>, u32) {
    let mut secrets = Vec::new();
    let mut builds: Vec<Flagged> = Vec::new();
    let mut large = Vec::new();
    for entry in entries {
        let mut parts = entry.path.split('/');
        let name = parts.next_back().unwrap_or(&entry.path);
        let folders: Vec<&str> = parts.collect();
        // A secret is listed on its own wherever it is, build folders included.
        let secret = entry.kind() != EntryKind::Submodule && is_secret(name);
        if secret {
            secrets.push(single(FlagKind::Secret, entry));
        }
        if let Some(depth) = folders.iter().position(|part| is_build_folder(part)) {
            let outer = folders[..=depth].join("/");
            match builds.last_mut() {
                Some(last) if last.path.as_deref() == Some(outer.as_str()) => {
                    last.files += 1;
                    last.bytes += entry.size;
                }
                _ => builds.push(Flagged {
                    kind: FlagKind::BuildOutput,
                    path: Some(outer),
                    files: 1,
                    bytes: entry.size,
                }),
            }
            continue;
        }
        if entry.kind() == EntryKind::Submodule {
            continue;
        }
        if !secret && entry.size > LARGE_FILE_BYTES {
            large.push(single(FlagKind::LargeFile, entry));
        }
    }
    for group in [&mut secrets, &mut builds, &mut large] {
        group.sort_by(|a, b| a.path.cmp(&b.path));
    }
    let mut flagged = secrets;
    flagged.extend(builds);
    flagged.extend(large);
    let total: u64 = entries.iter().map(|entry| entry.size).sum();
    let large_commit = (total > LARGE_COMMIT_BYTES).then(|| Flagged {
        kind: FlagKind::LargeCommit,
        path: None,
        files: u32::try_from(entries.len()).unwrap_or(u32::MAX),
        bytes: total,
    });
    // The large-commit line always stays: the per-path groups give it a place.
    let room = FLAGGED_LIMIT - usize::from(large_commit.is_some());
    let omitted = u32::try_from(flagged.len().saturating_sub(room)).unwrap_or(u32::MAX);
    flagged.truncate(room);
    flagged.extend(large_commit);
    (flagged, omitted)
}

fn single(kind: FlagKind, entry: &FileEntry) -> Flagged {
    Flagged {
        kind,
        path: Some(entry.path.clone()),
        files: 1,
        bytes: entry.size,
    }
}

fn is_build_folder(name: &str) -> bool {
    BUILD_FOLDERS
        .iter()
        .any(|build| name.eq_ignore_ascii_case(build))
}

fn is_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if name == ".env" {
        return true;
    }
    if name.starts_with(".env.") {
        return !ENV_EXAMPLES.contains(&name.as_str());
    }
    SECRET_EXTENSIONS.iter().any(|ext| name.ends_with(ext))
        || SECRET_NAMES.contains(&name.as_str())
        || name.starts_with("credentials.")
}
