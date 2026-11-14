//! The journaled writer (spec 2.6) and the restore that rollback, recovery and undo share.
//!
//! Every file goes through a temporary name next to its target, is fsynced and renamed over the
//! target; the content on disk is re-checked against the manifest before the temporary file is
//! written and again right before the rename. Everything here is blocking file I/O: callers run
//! it on the blocking pool.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::snapshot::{self, Content, Manifest, ManifestFile, State};

/// Where a test can inject a fault. Counters are positions in the order of operations (deletions
/// first, then writes, each sorted by path).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Point {
    /// Before the n-th operation does anything.
    Start(usize),
    /// After the n-th temporary file is written and fsynced, before the second re-check.
    AfterTemp(usize),
    /// After the n-th rename.
    AfterRename(usize),
    /// After the last operation, before the caller marks the apply as applied.
    AfterAll,
    /// After the n-th path of an undo is restored.
    UndoRestored(usize),
}

/// What an injected fault does.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    /// A failing I/O call.
    Fail,
    /// The process dies here: nothing after this point runs, nothing is cleaned up.
    Crash,
    /// Someone else writes these bytes to the target (an editor saving).
    Edit(Vec<u8>),
}

/// Fault injection for tests. In a normal build it is empty and `hit` does nothing.
#[derive(Debug, Clone, Default)]
pub(crate) struct Faults {
    #[cfg(test)]
    pub(super) plan: Vec<(Point, Action)>,
}

impl Faults {
    #[cfg(test)]
    pub(crate) fn at(mut self, point: Point, action: Action) -> Self {
        self.plan.push((point, action));
        self
    }

    #[cfg(test)]
    fn hit(&self, point: Point, target: &Path) -> Result<(), Interrupt> {
        for (at, action) in &self.plan {
            if *at != point {
                continue;
            }
            match action {
                Action::Fail => {
                    return Err(Interrupt::Io {
                        path: target.display().to_string(),
                        source: io::Error::other("injected I/O error"),
                    });
                }
                Action::Crash => return Err(Interrupt::Crash),
                Action::Edit(bytes) => {
                    fs::write(target, bytes).map_err(|source| Interrupt::Io {
                        path: target.display().to_string(),
                        source,
                    })?;
                }
            }
        }
        Ok(())
    }

    #[cfg(not(test))]
    #[expect(
        clippy::unused_self,
        clippy::unnecessary_wraps,
        reason = "same signature as the test build, where faults can be injected"
    )]
    fn hit(&self, _point: Point, _target: &Path) -> Result<(), Interrupt> {
        Ok(())
    }
}

/// Why a write or restore stopped.
#[derive(Debug)]
pub(super) enum Interrupt {
    /// A path no longer holds what the snapshot saw.
    Changed {
        path: String,
    },
    Io {
        path: String,
        source: io::Error,
    },
    /// A simulated kill (tests only).
    #[cfg_attr(not(test), expect(dead_code, reason = "only the tests inject a crash"))]
    Crash,
}

fn io_at(path: &str) -> impl FnOnce(io::Error) -> Interrupt + '_ {
    move |source| Interrupt::Io {
        path: path.to_owned(),
        source,
    }
}

/// What is on disk at `target` right now.
pub(super) fn current_state(target: &Path) -> io::Result<State> {
    let metadata = match fs::symlink_metadata(target) {
        Ok(m) => m,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(State::Absent);
        }
        Err(e) => return Err(e),
    };
    if metadata.file_type().is_symlink() {
        let link = fs::read_link(target)?;
        let text = link.to_string_lossy().into_owned();
        return Ok(State::Symlink {
            sha256: snapshot::sha256_hex(text.as_bytes()),
            target: text,
        });
    }
    if metadata.is_file() {
        let bytes = fs::read(target)?;
        return Ok(State::File {
            sha256: snapshot::sha256_hex(&bytes),
            exec: is_exec(&metadata),
        });
    }
    Ok(State::Other)
}

#[cfg(unix)]
fn is_exec(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_exec(_metadata: &fs::Metadata) -> bool {
    false
}

fn recheck(target: &Path, path: &str, expected: &State) -> Result<(), Interrupt> {
    if current_state(target).map_err(io_at(path))? == *expected {
        Ok(())
    } else {
        Err(Interrupt::Changed {
            path: path.to_owned(),
        })
    }
}

/// The order operations run in: deletions first (so a directory a deletion empties can become a
/// file), then writes, each sorted by path.
pub(super) fn order(manifest: &Manifest) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..manifest.files.len()).collect();
    indices.sort_by(|&x, &y| {
        let (fx, fy) = (&manifest.files[x], &manifest.files[y]);
        let deletes_first = |f: &ManifestFile| u8::from(f.after != State::Absent);
        deletes_first(fx)
            .cmp(&deletes_first(fy))
            .then_with(|| fx.path.cmp(&fy.path))
    });
    indices
}

/// Writes every path of the manifest (spec 2.6, step 2). `done` receives the numbers of the
/// paths completed so far, so a caller can roll exactly those back.
pub(super) fn write_all(
    folder: &Path,
    dir: &Path,
    manifest: &Manifest,
    faults: &Faults,
    done: &mut Vec<usize>,
) -> Result<(), Interrupt> {
    for (position, index) in order(manifest).into_iter().enumerate() {
        let file = &manifest.files[index];
        let target = folder.join(&file.path);
        faults.hit(Point::Start(position), &target)?;
        if file.after == State::Absent {
            delete(folder, &target, file)?;
        } else {
            put(folder, dir, manifest, file, position, faults)?;
        }
        faults.hit(Point::AfterRename(position), &target)?;
        done.push(file.n);
    }
    faults.hit(Point::AfterAll, folder)
}

fn delete(folder: &Path, target: &Path, file: &ManifestFile) -> Result<(), Interrupt> {
    recheck(target, &file.path, &file.before)?;
    fs::remove_file(target).map_err(io_at(&file.path))?;
    // As git does: a directory the deletion left empty goes too.
    let mut parent = target.parent();
    while let Some(dir) = parent {
        if dir == folder || !dir_is_empty(dir) || fs::remove_dir(dir).is_err() {
            break;
        }
        parent = dir.parent();
    }
    if let Some(dir) = parent {
        snapshot::sync_dir(dir).map_err(io_at(&file.path))?;
    }
    Ok(())
}

fn dir_is_empty(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none())
}

fn put(
    folder: &Path,
    dir: &Path,
    manifest: &Manifest,
    file: &ManifestFile,
    position: usize,
    faults: &Faults,
) -> Result<(), Interrupt> {
    let target = folder.join(&file.path);
    recheck(&target, &file.path, &file.before)?;
    let content = snapshot::read_side(dir, true, file.n, &file.after).map_err(io_at(&file.path))?;
    let temp = snapshot::temp_path(&target, &manifest.temp_tag);
    let prepared = prepare_temp(&target, &temp, &content, &file.path)
        .and_then(|()| faults.hit(Point::AfterTemp(position), &target))
        .and_then(|()| recheck(&target, &file.path, &file.before));
    if let Err(error) = prepared {
        if !matches!(error, Interrupt::Crash) {
            let _ = fs::remove_file(&temp);
        }
        return Err(error);
    }
    fs::rename(&temp, &target).map_err(io_at(&file.path))?;
    if let Some(parent) = target.parent() {
        snapshot::sync_dir(parent).map_err(io_at(&file.path))?;
    }
    Ok(())
}

/// Creates the parents, writes `content` to `temp` and fsyncs it, with the mode it will have.
fn prepare_temp(
    target: &Path,
    temp: &Path,
    content: &Content,
    path: &str,
) -> Result<(), Interrupt> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(io_at(path))?;
    }
    match fs::remove_file(temp) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_at(path)(e)),
    }
    match content {
        Content::Absent => Ok(()),
        Content::File { exec, bytes } => {
            snapshot::write_synced(temp, bytes).map_err(io_at(path))?;
            set_mode(target, temp, *exec).map_err(io_at(path))
        }
        Content::Symlink { target: link } => make_symlink(link, temp).map_err(io_at(path)),
    }
}

#[cfg(unix)]
fn make_symlink(link: &str, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(link, at)
}

#[cfg(not(unix))]
fn make_symlink(_link: &str, _at: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "symbolic links cannot be written on this platform",
    ))
}

/// The mode of the file that replaces `target`: its current permission bits with the execute
/// bits set as asked, or `0644` and `0755` for a new file.
#[cfg(unix)]
fn set_mode(target: &Path, temp: &Path, exec: bool) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let base = match fs::symlink_metadata(target) {
        Ok(m) if m.is_file() => m.permissions().mode() & 0o7777,
        _ => 0o644,
    };
    let mode = if exec {
        base | ((base & 0o444) >> 2) | 0o100
    } else {
        base & !0o111
    };
    fs::set_permissions(temp, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_target: &Path, _temp: &Path, _exec: bool) -> io::Result<()> {
    Ok(())
}

/// Puts `content` at `target` through a temporary file, without any re-check (restores only).
fn write_atomic(target: &Path, tag: &str, content: &Content, path: &str) -> Result<(), Interrupt> {
    let temp = snapshot::temp_path(target, tag);
    if let Err(error) = prepare_temp(target, &temp, content, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    fs::rename(&temp, target).map_err(io_at(path))?;
    if let Some(parent) = target.parent() {
        snapshot::sync_dir(parent).map_err(io_at(path))?;
    }
    Ok(())
}

/// Restores the `before` side of the paths numbered `indices` (they are known to hold their
/// `after` side): first removes the files that did not exist before, then writes the others, so
/// a path that swapped between file and directory comes back. A path that cannot be restored is
/// returned, not fatal. `on_restored` runs after each restored path.
pub(super) fn restore(
    folder: &Path,
    dir: &Path,
    manifest: &Manifest,
    indices: &[usize],
    faults: Option<&Faults>,
    on_restored: &mut dyn FnMut(usize) -> io::Result<()>,
) -> Result<(Vec<usize>, Vec<usize>), Interrupt> {
    let mut restored = Vec::new();
    let mut failed = Vec::new();
    let mut count = 0;
    let (removals, writes): (Vec<usize>, Vec<usize>) = indices
        .iter()
        .copied()
        .partition(|&i| matches!(file_of(manifest, i).before, State::Absent | State::Other));
    for index in removals.into_iter().chain(writes) {
        let file = file_of(manifest, index);
        let target = folder.join(&file.path);
        let outcome = match snapshot::read_side(dir, false, file.n, &file.before) {
            Ok(Content::Absent) => match fs::remove_file(&target) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(source) => Err(Interrupt::Io {
                    path: file.path.clone(),
                    source,
                }),
            },
            Ok(content) => write_atomic(&target, &manifest.temp_tag, &content, &file.path),
            Err(source) => Err(Interrupt::Io {
                path: file.path.clone(),
                source,
            }),
        };
        match outcome {
            Ok(()) => {
                restored.push(index);
                on_restored(file.n).map_err(io_at(&file.path))?;
                if let Some(faults) = faults {
                    faults.hit(Point::UndoRestored(count), &target)?;
                }
                count += 1;
            }
            Err(Interrupt::Crash) => return Err(Interrupt::Crash),
            Err(_) => failed.push(index),
        }
    }
    Ok((restored, failed))
}

fn file_of(manifest: &Manifest, index: usize) -> &ManifestFile {
    &manifest.files[index]
}

/// Removes the temporary files of every path of the manifest and the directories the apply
/// created, deepest first, when they are empty. Best effort: leftovers are harmless.
pub(super) fn clean_up(folder: &Path, manifest: &Manifest) {
    for file in &manifest.files {
        let _ = fs::remove_file(snapshot::temp_path(
            &folder.join(&file.path),
            &manifest.temp_tag,
        ));
    }
    for created in manifest.created_dirs.iter().rev() {
        let path: PathBuf = folder.join(created);
        let _ = fs::remove_dir(path);
    }
}

/// Rolls an apply back (spec 2.6): every path in `scope` (all when `None`) that holds its `after`
/// side is restored from `before`; one that holds its `before` side needs nothing; anything else
/// is left alone and returned. Temporary files and created directories are removed.
pub(super) fn rollback(
    folder: &Path,
    dir: &Path,
    manifest: &Manifest,
    scope: Option<&[usize]>,
) -> Vec<String> {
    let numbers: Vec<usize> = match scope {
        Some(done) => done.to_vec(),
        None => manifest.files.iter().map(|f| f.n).collect(),
    };
    let mut left = Vec::new();
    let mut to_restore = Vec::new();
    for n in numbers {
        let Some(index) = manifest.files.iter().position(|f| f.n == n) else {
            continue;
        };
        let file = file_of(manifest, index);
        if file.before == file.after {
            continue;
        }
        match current_state(&folder.join(&file.path)) {
            Ok(state) if state == file.after => to_restore.push(index),
            Ok(state) if state == file.before => {}
            _ => left.push(file.path.clone()),
        }
    }
    match restore(folder, dir, manifest, &to_restore, None, &mut |_| Ok(())) {
        Ok((_, failed)) => {
            left.extend(
                failed
                    .into_iter()
                    .map(|i| file_of(manifest, i).path.clone()),
            );
        }
        Err(Interrupt::Io { path, .. } | Interrupt::Changed { path }) => left.push(path),
        Err(Interrupt::Crash) => {}
    }
    clean_up(folder, manifest);
    left.sort();
    left.dedup();
    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply::plan::Entry;
    use crate::apply::snapshot::Payload;

    struct Fixture {
        _tmp: tempfile::TempDir,
        folder: PathBuf,
        dir: PathBuf,
        manifest: Manifest,
    }

    fn file(text: &str) -> Entry {
        Entry::File {
            exec: false,
            bytes: text.as_bytes().to_vec(),
        }
    }

    /// A folder holding `existing`, and a snapshot that turns each `(path, before, after)` into
    /// its after version.
    fn fixture(existing: &[(&str, &str)], changes: &[(&str, Entry, Entry)]) -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("folder");
        let dir = tmp.path().join("apply");
        for (path, text) in existing {
            let target = folder.join(path);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, text).unwrap();
        }
        fs::create_dir_all(&folder).unwrap();
        let mut files = Vec::new();
        let mut befores = Vec::new();
        let mut afters = Vec::new();
        for (n, (path, before, after)) in changes.iter().enumerate() {
            files.push(ManifestFile {
                n,
                path: (*path).to_owned(),
                before: State::of(before),
                after: State::of(after),
                index_oid: None,
            });
            befores.push((n, before));
            afters.push((n, after));
        }
        let manifest = Manifest {
            version: 1,
            apply_id: "abcd1234".into(),
            folder: folder.clone(),
            folder_head: None,
            folder_branch: None,
            dirty_paths: Vec::new(),
            created_dirs: Vec::new(),
            temp_tag: "abcd1234".into(),
            files,
        };
        let b: Vec<_> = befores
            .iter()
            .map(|(n, entry)| Payload { n: *n, entry })
            .collect();
        let a: Vec<_> = afters
            .iter()
            .map(|(n, entry)| Payload { n: *n, entry })
            .collect();
        snapshot::create(&dir, &manifest, &b, &a).unwrap();
        Fixture {
            _tmp: tmp,
            folder,
            dir,
            manifest,
        }
    }

    fn read(f: &Fixture, path: &str) -> Option<String> {
        fs::read_to_string(f.folder.join(path)).ok()
    }

    fn run(f: &Fixture, faults: &Faults) -> (Result<(), Interrupt>, Vec<usize>) {
        let mut done = Vec::new();
        let result = write_all(&f.folder, &f.dir, &f.manifest, faults, &mut done);
        (result, done)
    }

    fn two_files() -> Fixture {
        fixture(
            &[("a.txt", "a0"), ("b.txt", "b0")],
            &[
                ("a.txt", file("a0"), file("a1")),
                ("b.txt", file("b0"), file("b1")),
            ],
        )
    }

    #[test]
    fn writes_every_path_and_leaves_no_temporary_file() {
        let f = two_files();
        let (result, done) = run(&f, &Faults::default());
        assert!(result.is_ok());
        assert_eq!(done, vec![0, 1]);
        assert_eq!(read(&f, "a.txt").as_deref(), Some("a1"));
        assert_eq!(read(&f, "b.txt").as_deref(), Some("b1"));
        let names: Vec<_> = fs::read_dir(&f.folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
    }

    #[test]
    fn creates_parents_and_deletes_with_empty_directory_cleanup() {
        let f = fixture(
            &[("old/dir/gone.txt", "x")],
            &[
                ("old/dir/gone.txt", file("x"), Entry::Absent),
                ("new/deep/made.txt", Entry::Absent, file("m")),
            ],
        );
        let (result, _) = run(&f, &Faults::default());
        assert!(result.is_ok());
        assert!(!f.folder.join("old").exists(), "empty directories go");
        assert_eq!(read(&f, "new/deep/made.txt").as_deref(), Some("m"));
    }

    #[test]
    fn a_path_that_changed_since_the_snapshot_stops_the_apply() {
        let f = two_files();
        fs::write(f.folder.join("b.txt"), "edited").unwrap();
        let (result, done) = run(&f, &Faults::default());
        assert!(matches!(result, Err(Interrupt::Changed { ref path }) if path == "b.txt"));
        assert_eq!(done, vec![0]);
        let left = rollback(&f.folder, &f.dir, &f.manifest, Some(&done));
        assert!(left.is_empty());
        assert_eq!(read(&f, "a.txt").as_deref(), Some("a0"));
        assert_eq!(read(&f, "b.txt").as_deref(), Some("edited"));
    }

    #[test]
    fn an_edit_between_the_recheck_and_the_rename_is_caught_by_the_second_recheck() {
        let f = two_files();
        let faults = Faults::default().at(Point::AfterTemp(1), Action::Edit(b"editor".to_vec()));
        let (result, done) = run(&f, &faults);
        assert!(matches!(result, Err(Interrupt::Changed { .. })));
        let left = rollback(&f.folder, &f.dir, &f.manifest, Some(&done));
        assert!(left.is_empty());
        assert_eq!(read(&f, "a.txt").as_deref(), Some("a0"));
        assert_eq!(read(&f, "b.txt").as_deref(), Some("editor"));
        assert!(!snapshot::temp_path(&f.folder.join("b.txt"), "abcd1234").exists());
    }

    #[test]
    fn an_io_error_on_the_nth_file_rolls_back_the_earlier_ones() {
        let f = two_files();
        let faults = Faults::default().at(Point::Start(1), Action::Fail);
        let (result, done) = run(&f, &faults);
        assert!(matches!(result, Err(Interrupt::Io { .. })));
        assert!(rollback(&f.folder, &f.dir, &f.manifest, Some(&done)).is_empty());
        assert_eq!(read(&f, "a.txt").as_deref(), Some("a0"));
        assert_eq!(read(&f, "b.txt").as_deref(), Some("b0"));
    }

    #[test]
    fn rollback_after_a_crash_restores_and_cleans_temporary_files() {
        for point in [
            Point::AfterTemp(0),
            Point::AfterRename(0),
            Point::AfterTemp(1),
            Point::AfterRename(1),
            Point::AfterAll,
        ] {
            let f = two_files();
            let faults = Faults::default().at(point, Action::Crash);
            let (result, _) = run(&f, &faults);
            assert!(matches!(result, Err(Interrupt::Crash)), "{point:?}");
            // Recovery has only the manifest.
            assert!(
                rollback(&f.folder, &f.dir, &f.manifest, None).is_empty(),
                "{point:?}"
            );
            assert_eq!(read(&f, "a.txt").as_deref(), Some("a0"), "{point:?}");
            assert_eq!(read(&f, "b.txt").as_deref(), Some("b0"), "{point:?}");
            let names = fs::read_dir(&f.folder).unwrap().count();
            assert_eq!(names, 2, "no temporary file left at {point:?}");
        }
    }

    #[test]
    fn recovery_lists_what_it_cannot_prove_is_its_own() {
        let f = two_files();
        let faults = Faults::default().at(Point::AfterRename(0), Action::Crash);
        let _ = run(&f, &faults);
        // After the crash the user edits the written file.
        fs::write(f.folder.join("a.txt"), "user").unwrap();
        let left = rollback(&f.folder, &f.dir, &f.manifest, None);
        assert_eq!(left, vec!["a.txt".to_owned()]);
        assert_eq!(read(&f, "a.txt").as_deref(), Some("user"));
    }

    #[test]
    fn rollback_brings_a_deleted_file_and_its_directory_back() {
        let f = fixture(
            &[("d/x.txt", "x")],
            &[("d/x.txt", file("x"), Entry::Absent)],
        );
        let (result, done) = run(&f, &Faults::default());
        assert!(result.is_ok());
        assert!(!f.folder.join("d").exists());
        assert!(rollback(&f.folder, &f.dir, &f.manifest, Some(&done)).is_empty());
        assert_eq!(read(&f, "d/x.txt").as_deref(), Some("x"));
    }

    #[test]
    fn rollback_removes_created_directories_when_empty() {
        let mut f = fixture(&[], &[("n/m/new.txt", Entry::Absent, file("new"))]);
        f.manifest.created_dirs = vec!["n".into(), "n/m".into()];
        let (result, done) = run(&f, &Faults::default());
        assert!(result.is_ok());
        assert!(rollback(&f.folder, &f.dir, &f.manifest, Some(&done)).is_empty());
        assert!(!f.folder.join("n").exists());
    }

    #[cfg(unix)]
    #[test]
    fn modes_are_set_and_existing_permissions_are_kept() {
        use std::os::unix::fs::PermissionsExt;
        let f = fixture(
            &[("run.sh", "old"), ("keep.txt", "k")],
            &[
                (
                    "run.sh",
                    file("old"),
                    Entry::File {
                        exec: true,
                        bytes: b"new".to_vec(),
                    },
                ),
                ("keep.txt", file("k"), file("k2")),
            ],
        );
        fs::set_permissions(f.folder.join("keep.txt"), fs::Permissions::from_mode(0o600)).unwrap();
        let (result, _) = run(&f, &Faults::default());
        assert!(result.is_ok());
        let mode = |p: &str| fs::metadata(f.folder.join(p)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode("run.sh"), 0o755);
        assert_eq!(mode("keep.txt"), 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_written_as_a_link() {
        let f = fixture(
            &[],
            &[(
                "link",
                Entry::Absent,
                Entry::Symlink {
                    target: "target.txt".into(),
                },
            )],
        );
        let (result, _) = run(&f, &Faults::default());
        assert!(result.is_ok());
        assert_eq!(
            fs::read_link(f.folder.join("link")).unwrap(),
            Path::new("target.txt")
        );
    }

    #[test]
    fn deletions_run_before_writes_so_a_directory_can_become_a_file() {
        let f = fixture(
            &[("a/inner.txt", "i")],
            &[
                ("a", Entry::Absent, file("now a file")),
                ("a/inner.txt", file("i"), Entry::Absent),
            ],
        );
        let (result, _) = run(&f, &Faults::default());
        assert!(result.is_ok());
        assert_eq!(read(&f, "a").as_deref(), Some("now a file"));
    }
}
