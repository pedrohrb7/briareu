//! What the commit would hold, as the preview lists it (pure): the staged entries of git, the
//! tree of folders over them, counts and sizes rolled up. Paths, modes and sizes only, never
//! content.

/// The git mode of a symbolic link.
pub(crate) const MODE_SYMLINK: u32 = 0o120_000;
/// The git mode of a gitlink (a nested repository).
pub(crate) const MODE_GITLINK: u32 = 0o160_000;

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryKind {
    Folder,
    File,
    Symlink,
    Submodule,
}

/// One staged entry: git's `(mode, oid, path)` and the size of its blob as git stores it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileEntry {
    pub(crate) mode: u32,
    pub(crate) oid: String,
    pub(crate) path: String,
    /// Bytes of the stored blob (after clean filters); 0 for a gitlink. For a symbolic link,
    /// the length of its target.
    pub(crate) size: u64,
}

impl FileEntry {
    pub(crate) fn kind(&self) -> EntryKind {
        match self.mode {
            MODE_SYMLINK => EntryKind::Symlink,
            MODE_GITLINK => EntryKind::Submodule,
            _ => EntryKind::File,
        }
    }
}

/// One line of a listing: a folder with everything under it rolled up, or one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// From the top of the folder, with `/`.
    pub(crate) path: String,
    pub(crate) name: String,
    pub(crate) kind: EntryKind,
    /// Entries under a folder; 1 for anything else.
    pub(crate) files: u32,
    pub(crate) bytes: u64,
}

/// Every entry of a preview, sorted by path in byte order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Entries {
    files: Vec<FileEntry>,
}

impl Entries {
    pub(crate) fn new(mut files: Vec<FileEntry>) -> Self {
        files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
        Self { files }
    }

    #[cfg(test)]
    pub(crate) fn all(&self) -> &[FileEntry] {
        &self.files
    }

    /// The number of entries (`files` of the preview).
    pub(crate) fn count(&self) -> u32 {
        u32::try_from(self.files.len()).unwrap_or(u32::MAX)
    }

    pub(crate) fn total_bytes(&self) -> u64 {
        self.files.iter().map(|entry| entry.size).sum()
    }

    /// The entries under `dir` (`""` is the top).
    fn under(&self, dir: &str) -> Option<(&[FileEntry], usize)> {
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let start = self
            .files
            .partition_point(|e| e.path.as_str() < prefix.as_str());
        let len = self.files[start..]
            .iter()
            .take_while(|e| e.path.starts_with(&prefix))
            .count();
        if len == 0 && !dir.is_empty() {
            return None;
        }
        Some((&self.files[start..start + len], prefix.len()))
    }

    /// One level of `dir`: folders first, then the other entries, each by name in byte order.
    /// `None` when `dir` is not a folder of this preview.
    pub(crate) fn level(&self, dir: &str) -> Option<Vec<Entry>> {
        let (under, cut) = self.under(dir)?;
        let mut folders: Vec<Entry> = Vec::new();
        let mut others = Vec::new();
        for file in under {
            let rest = &file.path[cut..];
            if let Some((name, _)) = rest.split_once('/') {
                match folders.last_mut() {
                    Some(last) if last.name == name => {
                        last.files += 1;
                        last.bytes += file.size;
                    }
                    _ => folders.push(Entry {
                        path: format!("{}{name}", &file.path[..cut]),
                        name: name.to_owned(),
                        kind: EntryKind::Folder,
                        files: 1,
                        bytes: file.size,
                    }),
                }
            } else {
                others.push(leaf(file, rest));
            }
        }
        let by_name = |a: &Entry, b: &Entry| a.name.as_bytes().cmp(b.name.as_bytes());
        folders.sort_by(by_name);
        others.sort_by(by_name);
        folders.extend(others);
        Some(folders)
    }

    /// Every entry under `dir`, folders left out, by path. `None` when `dir` is not a folder.
    pub(crate) fn recursive(&self, dir: &str) -> Option<Vec<Entry>> {
        let (under, _) = self.under(dir)?;
        Some(
            under
                .iter()
                .map(|file| leaf(file, file.path.rsplit('/').next().unwrap_or(&file.path)))
                .collect(),
        )
    }
}

fn leaf(file: &FileEntry, name: &str) -> Entry {
    Entry {
        path: file.path.clone(),
        name: name.to_owned(),
        kind: file.kind(),
        files: 1,
        bytes: file.size,
    }
}
