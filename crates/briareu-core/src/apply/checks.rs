//! Folder checks (spec 2.2, second table): what is on disk around a path the apply would write
//! or delete. They turn a write into a conflict, so nothing is overwritten that the user's diff
//! cannot see. The disk probe is blocking; the classification is pure.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use super::plan::ConflictKind;

/// What is at the path itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum At {
    Absent,
    File,
    Symlink,
    /// A directory. `foreign` when a write there cannot succeed: it holds something the apply does
    /// not delete, or nothing at all (an empty directory is not removed by a deletion).
    Dir {
        foreign: bool,
    },
    Other,
}

/// The disk around one path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Probe {
    /// A parent component is a symbolic link.
    pub(super) symlink_parent: bool,
    /// A parent component is a file the apply does not delete.
    pub(super) file_parent: bool,
    pub(super) at: At,
    /// With `core.ignorecase`: the name of another entry that differs from a component only in
    /// case.
    pub(super) case_variant: Option<String>,
}

/// Looks at `path` below `folder`. `deletes` are the paths the apply deletes (they do not count
/// as obstacles); `ignorecase` is the folder's `core.ignorecase`.
pub(super) fn probe(
    folder: &Path,
    path: &str,
    deletes: &HashSet<&str>,
    ignorecase: bool,
) -> io::Result<Probe> {
    let mut symlink_parent = false;
    let mut file_parent = false;
    let mut case_variant = None;
    let mut current = folder.to_path_buf();
    let mut relative = String::new();
    let components: Vec<&str> = path.split('/').collect();
    let mut at = At::Absent;
    for (position, component) in components.iter().enumerate() {
        if ignorecase && case_variant.is_none() {
            case_variant = find_case_variant(&current, component, &relative, deletes)?;
        }
        current.push(component);
        if !relative.is_empty() {
            relative.push('/');
        }
        relative.push_str(component);
        let last = position + 1 == components.len();
        let metadata = match fs::symlink_metadata(&current) {
            Ok(m) => m,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                break;
            }
            Err(e) => return Err(e),
        };
        let kind = metadata.file_type();
        if last {
            at = if kind.is_symlink() {
                At::Symlink
            } else if kind.is_file() {
                At::File
            } else if kind.is_dir() {
                At::Dir {
                    foreign: dir_is_foreign(&current, &relative, deletes)?,
                }
            } else {
                At::Other
            };
        } else if kind.is_symlink() {
            symlink_parent = true;
            break;
        } else if !kind.is_dir() {
            if !deletes.contains(relative.as_str()) {
                file_parent = true;
            }
            break;
        }
    }
    Ok(Probe {
        symlink_parent,
        file_parent,
        at,
        case_variant,
    })
}

fn find_case_variant(
    parent: &Path,
    component: &str,
    parent_relative: &str,
    deletes: &HashSet<&str>,
) -> io::Result<Option<String>> {
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let wanted = component.to_lowercase();
    let mut exact = false;
    let mut variant = None;
    for entry in entries {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name == component {
            exact = true;
        } else if name.to_lowercase() == wanted {
            let relative = if parent_relative.is_empty() {
                name.clone()
            } else {
                format!("{parent_relative}/{name}")
            };
            if !deletes.contains(relative.as_str()) {
                variant = Some(relative);
            }
        }
    }
    // A case variant matters only when the exact name is not what is there.
    Ok(if exact { None } else { variant })
}

/// Whether a directory blocks a write at its path (see [`At::Dir`]).
fn dir_is_foreign(dir: &Path, relative: &str, deletes: &HashSet<&str>) -> io::Result<bool> {
    let mut any_file = false;
    let mut any_foreign = false;
    walk(dir, relative, deletes, &mut any_file, &mut any_foreign)?;
    Ok(any_foreign || !any_file)
}

fn walk(
    dir: &Path,
    relative: &str,
    deletes: &HashSet<&str>,
    any_file: &mut bool,
    any_foreign: &mut bool,
) -> io::Result<()> {
    let mut empty = true;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        empty = false;
        let name = entry.file_name().to_string_lossy().into_owned();
        let child = format!("{relative}/{name}");
        if entry.file_type()?.is_dir() {
            walk(&entry.path(), &child, deletes, any_file, any_foreign)?;
        } else if deletes.contains(child.as_str()) {
            *any_file = true;
        } else {
            *any_file = true;
            *any_foreign = true;
        }
        if *any_foreign {
            return Ok(());
        }
    }
    if empty {
        // An empty directory stays after the deletions, and a file cannot replace it.
        *any_foreign = true;
    }
    Ok(())
}

/// What git and the index say about a path.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Index {
    /// An ignore rule matches the path.
    pub(super) ignored: bool,
    /// The path has an index entry (a force-added file matching a rule is not an ignored file).
    pub(super) tracked: bool,
    /// The index entry has the skip-worktree bit.
    pub(super) sparse: bool,
}

/// The first folder check that applies to a path, in the order of the spec's table.
pub(super) fn classify(probe: &Probe, index: Index, writing: bool) -> Option<ConflictKind> {
    if writing && index.ignored && !index.tracked && probe.at != At::Absent {
        return Some(ConflictKind::IgnoredFile);
    }
    if writing && (probe.file_parent || matches!(probe.at, At::Dir { foreign: true } | At::Other)) {
        return Some(ConflictKind::FileDirectory);
    }
    if probe.symlink_parent {
        return Some(ConflictKind::SymlinkInPath);
    }
    if writing && probe.case_variant.is_some() {
        return Some(ConflictKind::CaseClash);
    }
    if index.sparse {
        return Some(ConflictKind::OutsideSparse);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[&str]) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        for file in files {
            let target = tmp.path().join(file);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, "x").unwrap();
        }
        tmp
    }

    fn none() -> HashSet<&'static str> {
        HashSet::new()
    }

    #[test]
    fn a_clean_path_has_no_conflict() {
        let tmp = tree(&["a/b.txt"]);
        let p = probe(tmp.path(), "a/new.txt", &none(), false).unwrap();
        assert_eq!(p.at, At::Absent);
        assert_eq!(classify(&p, Index::default(), true), None);
        let p = probe(tmp.path(), "fresh/deep/new.txt", &none(), false).unwrap();
        assert_eq!(classify(&p, Index::default(), true), None);
    }

    #[test]
    fn a_file_where_a_directory_is_needed_and_the_reverse() {
        let tmp = tree(&["a", "d/inner.txt"]);
        let under_file = probe(tmp.path(), "a/b/c.txt", &none(), false).unwrap();
        assert!(under_file.file_parent);
        assert_eq!(
            classify(&under_file, Index::default(), true),
            Some(ConflictKind::FileDirectory)
        );
        let dir_there = probe(tmp.path(), "d", &none(), false).unwrap();
        assert_eq!(dir_there.at, At::Dir { foreign: true });
        assert_eq!(
            classify(&dir_there, Index::default(), true),
            Some(ConflictKind::FileDirectory)
        );
    }

    #[test]
    fn a_directory_the_apply_empties_is_not_an_obstacle() {
        let tmp = tree(&["d/inner.txt", "d/sub/deep.txt"]);
        let deletes: HashSet<&str> = ["d/inner.txt", "d/sub/deep.txt"].into_iter().collect();
        let p = probe(tmp.path(), "d", &deletes, false).unwrap();
        assert_eq!(p.at, At::Dir { foreign: false });
        let partial: HashSet<&str> = ["d/inner.txt"].into_iter().collect();
        let p = probe(tmp.path(), "d", &partial, false).unwrap();
        assert_eq!(p.at, At::Dir { foreign: true });
    }

    #[test]
    fn an_empty_directory_blocks_a_file() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("e")).unwrap();
        let p = probe(tmp.path(), "e", &none(), false).unwrap();
        assert_eq!(p.at, At::Dir { foreign: true });
    }

    #[test]
    fn a_file_the_apply_deletes_may_become_a_directory() {
        let tmp = tree(&["a"]);
        let deletes: HashSet<&str> = ["a"].into_iter().collect();
        let p = probe(tmp.path(), "a/new.txt", &deletes, false).unwrap();
        assert!(!p.file_parent);
        assert_eq!(classify(&p, Index::default(), true), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_parent_is_refused_for_writes_and_deletes() {
        let tmp = tree(&["real/x.txt"]);
        std::os::unix::fs::symlink("real", tmp.path().join("link")).unwrap();
        let p = probe(tmp.path(), "link/x.txt", &none(), false).unwrap();
        assert!(p.symlink_parent);
        for writing in [true, false] {
            assert_eq!(
                classify(&p, Index::default(), writing),
                Some(ConflictKind::SymlinkInPath)
            );
        }
    }

    #[test]
    fn ignored_files_conflict_unless_tracked_or_absent() {
        let tmp = tree(&["build.log"]);
        let present = probe(tmp.path(), "build.log", &none(), false).unwrap();
        let ignored = Index {
            ignored: true,
            ..Index::default()
        };
        assert_eq!(
            classify(&present, ignored, true),
            Some(ConflictKind::IgnoredFile)
        );
        let tracked = Index {
            tracked: true,
            ..ignored
        };
        assert_eq!(classify(&present, tracked, true), None);
        let absent = probe(tmp.path(), "other.log", &none(), false).unwrap();
        assert_eq!(classify(&absent, ignored, true), None);
    }

    #[test]
    fn case_variants_count_only_with_ignorecase() {
        let tmp = tree(&["Readme.md"]);
        let off = probe(tmp.path(), "README.md", &none(), false).unwrap();
        assert_eq!(off.case_variant, None);
        let on = probe(tmp.path(), "README.md", &none(), true).unwrap();
        assert_eq!(on.case_variant.as_deref(), Some("Readme.md"));
        assert_eq!(
            classify(&on, Index::default(), true),
            Some(ConflictKind::CaseClash)
        );
        // The exact name present: no clash.
        let exact = probe(tmp.path(), "Readme.md", &none(), true).unwrap();
        assert_eq!(exact.case_variant, None);
        // A variant the apply deletes (a case-only rename) is fine.
        let deletes: HashSet<&str> = ["Readme.md"].into_iter().collect();
        let renamed = probe(tmp.path(), "README.md", &deletes, true).unwrap();
        assert_eq!(renamed.case_variant, None);
    }

    #[test]
    fn a_case_variant_of_a_directory_component_counts() {
        let tmp = tree(&["Src/a.txt"]);
        let p = probe(tmp.path(), "src/b.txt", &none(), true).unwrap();
        assert_eq!(p.case_variant.as_deref(), Some("Src"));
    }

    #[test]
    fn sparse_paths_are_outside_for_writes_and_deletes() {
        let p = Probe {
            symlink_parent: false,
            file_parent: false,
            at: At::Absent,
            case_variant: None,
        };
        let sparse = Index {
            sparse: true,
            ..Index::default()
        };
        assert_eq!(
            classify(&p, sparse, false),
            Some(ConflictKind::OutsideSparse)
        );
        assert_eq!(
            classify(&p, sparse, true),
            Some(ConflictKind::OutsideSparse)
        );
    }
}
