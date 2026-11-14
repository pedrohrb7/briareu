//! The snapshot of one apply (spec 2.5): the exact bytes the apply replaces (`before/<n>`), the
//! bytes it writes (`after/<n>`) and `manifest.json`, all in the apply's folder of the data
//! directory. Files are named by number, never by path. Nothing here touches the user's folder
//! or repository.

use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::plan::Entry;

const MANIFEST: &str = "manifest.json";
const BEFORE: &str = "before";
const AFTER: &str = "after";
const UNDO_JOURNAL: &str = "undo-progress.log";

/// SHA-256 of `bytes`, lowercase hex.
pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest.as_slice() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// What one path holds, as the manifest records it. Equality is the test "the content on disk is
/// the one the apply saw".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum State {
    Absent,
    File {
        sha256: String,
        exec: bool,
    },
    Symlink {
        sha256: String,
        target: String,
    },
    /// Something else is there (a directory, a device). Never stored in a manifest.
    Other,
}

impl State {
    /// The state a version of a path will have once written.
    pub(super) fn of(entry: &Entry) -> Self {
        match entry {
            Entry::Absent | Entry::Gitlink { .. } => Self::Absent,
            Entry::File { exec, bytes } => Self::File {
                sha256: sha256_hex(bytes),
                exec: *exec,
            },
            Entry::Symlink { target } => Self::Symlink {
                sha256: sha256_hex(target.as_bytes()),
                target: target.clone(),
            },
        }
    }
}

/// One path of the manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ManifestFile {
    pub(super) n: usize,
    pub(super) path: String,
    pub(super) before: State,
    pub(super) after: State,
    /// The folder's index entry (stage 0 blob id) when the apply started; `None` when the path
    /// was not in the index.
    pub(super) index_oid: Option<String>,
}

/// `manifest.json`, version 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Manifest {
    pub(super) version: u32,
    pub(super) apply_id: String,
    /// The folder the apply wrote to.
    pub(super) folder: PathBuf,
    pub(super) folder_head: Option<String>,
    pub(super) folder_branch: Option<String>,
    /// The folder's dirty paths at that time (record only).
    pub(super) dirty_paths: Vec<String>,
    /// Directories the apply creates, shallowest first.
    pub(super) created_dirs: Vec<String>,
    /// The tag in the names of the temporary files (`.<name>.briareu-<tag>.tmp`).
    pub(super) temp_tag: String,
    pub(super) files: Vec<ManifestFile>,
}

/// The temporary file next to `target` that a write goes through.
pub(super) fn temp_path(target: &Path, tag: &str) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    target.with_file_name(format!(".{name}.briareu-{tag}.tmp"))
}

/// The bytes to write or keep for one side of one path.
pub(super) struct Payload<'a> {
    pub(super) n: usize,
    pub(super) entry: &'a Entry,
}

/// Writes the snapshot: the copies, then the manifest, each fsynced, then the folders.
pub(super) fn create(
    dir: &Path,
    manifest: &Manifest,
    befores: &[Payload<'_>],
    afters: &[Payload<'_>],
) -> io::Result<()> {
    fs::create_dir_all(dir.join(BEFORE))?;
    fs::create_dir_all(dir.join(AFTER))?;
    for (side, payloads) in [(BEFORE, befores), (AFTER, afters)] {
        for payload in payloads {
            if let Entry::File { bytes, .. } = payload.entry {
                write_synced(&dir.join(side).join(payload.n.to_string()), bytes)?;
            }
        }
        sync_dir(&dir.join(side))?;
    }
    let json = serde_json::to_vec_pretty(manifest).map_err(io::Error::other)?;
    write_synced(&dir.join(MANIFEST), &json)?;
    sync_dir(dir)
}

/// Reads `manifest.json`.
pub(super) fn load(dir: &Path) -> io::Result<Manifest> {
    let bytes = fs::read(dir.join(MANIFEST))?;
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if manifest.version != 1 {
        return Err(io::Error::other(format!(
            "unsupported snapshot manifest version {}",
            manifest.version
        )));
    }
    Ok(manifest)
}

/// What a `State` holds, to write it back: the file copy for a file, the target for a symlink.
pub(super) enum Content {
    Absent,
    File { exec: bool, bytes: Vec<u8> },
    Symlink { target: String },
}

/// The copy of one side of path `n`.
pub(super) fn read_side(dir: &Path, after: bool, n: usize, state: &State) -> io::Result<Content> {
    match state {
        State::Absent | State::Other => Ok(Content::Absent),
        State::Symlink { target, .. } => Ok(Content::Symlink {
            target: target.clone(),
        }),
        State::File { exec, sha256 } => {
            let side = if after { AFTER } else { BEFORE };
            let bytes = fs::read(dir.join(side).join(n.to_string()))?;
            if sha256_hex(&bytes) != *sha256 {
                return Err(io::Error::other(format!(
                    "snapshot copy {side}/{n} does not match its manifest hash"
                )));
            }
            Ok(Content::File { exec: *exec, bytes })
        }
    }
}

/// Deletes the copies (`before/`, `after/`, the undo journal); the manifest stays as the record
/// of what the apply touched. Missing folders are fine.
pub(super) fn prune(dir: &Path) -> io::Result<()> {
    for name in [BEFORE, AFTER] {
        match fs::remove_dir_all(dir.join(name)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    match fs::remove_file(dir.join(UNDO_JOURNAL)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Removes the whole snapshot folder (a rolled-back apply after recovery).
pub(super) fn remove_all(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Records that path `n` was restored by an undo, so a rerun after a crash can report it.
pub(super) fn journal_restored(dir: &Path, n: usize) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(UNDO_JOURNAL))?;
    writeln!(file, "{n}")?;
    file.sync_data()
}

/// The paths a previous, interrupted undo restored.
pub(super) fn journal_read(dir: &Path) -> Vec<usize> {
    fs::read_to_string(dir.join(UNDO_JOURNAL))
        .map(|text| text.lines().filter_map(|l| l.trim().parse().ok()).collect())
        .unwrap_or_default()
}

/// Writes `bytes` to `path` and fsyncs the file.
pub(super) fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// fsync of a directory, so a rename or a creation in it survives a crash. A no-op where the
/// platform cannot open directories.
pub(super) fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        fs::File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str, exec: bool) -> Entry {
        Entry::File {
            exec,
            bytes: text.as_bytes().to_vec(),
        }
    }

    fn manifest(folder: &Path) -> Manifest {
        Manifest {
            version: 1,
            apply_id: "abcd1234".into(),
            folder: folder.to_owned(),
            folder_head: Some("h".into()),
            folder_branch: None,
            dirty_paths: vec!["x".into()],
            created_dirs: vec!["d".into()],
            temp_tag: "abcd1234".into(),
            files: vec![ManifestFile {
                n: 0,
                path: "a.txt".into(),
                before: State::of(&file("old", false)),
                after: State::of(&file("new", true)),
                index_oid: None,
            }],
        }
    }

    #[test]
    fn sha256_matches_the_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_snapshot_round_trips_and_names_files_by_number() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("apply");
        let m = manifest(tmp.path());
        let (b, a) = (file("old", false), file("new", true));
        create(
            &dir,
            &m,
            &[Payload { n: 0, entry: &b }],
            &[Payload { n: 0, entry: &a }],
        )
        .unwrap();
        assert_eq!(fs::read(dir.join("before/0")).unwrap(), b"old");
        assert_eq!(fs::read(dir.join("after/0")).unwrap(), b"new");
        assert_eq!(load(&dir).unwrap(), m);
        let Content::File { exec, bytes } = read_side(&dir, true, 0, &m.files[0].after).unwrap()
        else {
            panic!("a file");
        };
        assert!(exec);
        assert_eq!(bytes, b"new");
    }

    #[test]
    fn a_corrupted_copy_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("apply");
        let m = manifest(tmp.path());
        let (b, a) = (file("old", false), file("new", true));
        create(
            &dir,
            &m,
            &[Payload { n: 0, entry: &b }],
            &[Payload { n: 0, entry: &a }],
        )
        .unwrap();
        fs::write(dir.join("before/0"), b"tampered").unwrap();
        assert!(read_side(&dir, false, 0, &m.files[0].before).is_err());
    }

    #[test]
    fn prune_keeps_the_manifest_and_is_repeatable() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("apply");
        let m = manifest(tmp.path());
        let b = file("old", false);
        create(&dir, &m, &[Payload { n: 0, entry: &b }], &[]).unwrap();
        journal_restored(&dir, 3).unwrap();
        prune(&dir).unwrap();
        prune(&dir).unwrap();
        assert!(!dir.join("before").exists() && !dir.join("after").exists());
        assert!(dir.join("manifest.json").exists());
        assert!(journal_read(&dir).is_empty());
    }

    #[test]
    fn the_undo_journal_lists_restored_numbers() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(journal_read(tmp.path()).is_empty());
        journal_restored(tmp.path(), 2).unwrap();
        journal_restored(tmp.path(), 0).unwrap();
        assert_eq!(journal_read(tmp.path()), vec![2, 0]);
    }

    #[test]
    fn temp_names_sit_next_to_the_target() {
        let t = temp_path(Path::new("/f/dir/a.txt"), "abcd1234");
        assert_eq!(t, Path::new("/f/dir/.a.txt.briareu-abcd1234.tmp"));
    }

    #[test]
    fn state_equality_is_content_and_mode() {
        assert_eq!(State::of(&file("x", false)), State::of(&file("x", false)));
        assert_ne!(State::of(&file("x", false)), State::of(&file("x", true)));
        assert_ne!(State::of(&file("x", false)), State::of(&file("y", false)));
        assert_ne!(State::of(&file("x", false)), State::Absent);
    }
}
