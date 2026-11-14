//! Path safety (spec 2.2). Every path an apply writes comes from a git tree and is relative to
//! the folder. Git itself refuses the shapes rejected here; this is defense in depth, so a
//! crafted tree can never make the writer leave the folder or touch `.git`.

/// Why a path is not safe to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unsafe {
    Empty,
    Absolute,
    /// An empty, `.` or `..` component.
    BadComponent,
    /// A component named `.git`, in any case.
    GitDirectory,
    /// A NUL byte.
    Nul,
    /// A Windows reserved device name.
    ReservedName,
    /// A character Windows paths cannot hold (`:`, `\`, `<`, `>`, `"`, `|`, `?`, `*`).
    ForbiddenCharacter,
    /// A component that ends in a space or a dot (Windows drops it).
    TrailingDotOrSpace,
}

/// Checks `path` for the platform this build runs on.
pub(super) fn check(path: &str) -> Result<(), Unsafe> {
    check_for(path, cfg!(windows))
}

/// Checks `path` as the given platform would see it. `windows` adds the Windows-only rules; the
/// function is a plain `bool` switch so the Windows table is tested on every platform.
pub(super) fn check_for(path: &str, windows: bool) -> Result<(), Unsafe> {
    if path.is_empty() {
        return Err(Unsafe::Empty);
    }
    if path.contains('\0') {
        return Err(Unsafe::Nul);
    }
    if path.starts_with('/') || (windows && path.starts_with('\\')) {
        return Err(Unsafe::Absolute);
    }
    for component in path.split('/') {
        if matches!(component, "" | "." | "..") {
            return Err(Unsafe::BadComponent);
        }
        if component.eq_ignore_ascii_case(".git") {
            return Err(Unsafe::GitDirectory);
        }
        if windows {
            check_windows_component(component)?;
        }
    }
    Ok(())
}

fn check_windows_component(component: &str) -> Result<(), Unsafe> {
    if component
        .chars()
        .any(|c| matches!(c, ':' | '\\' | '<' | '>' | '"' | '|' | '?' | '*') || c.is_control())
    {
        return Err(Unsafe::ForbiddenCharacter);
    }
    if component.ends_with(' ') || component.ends_with('.') {
        // `.git.` and `.git ` name `.git` on NTFS; any other such name loses its tail.
        return if component
            .trim_end_matches([' ', '.'])
            .eq_ignore_ascii_case(".git")
        {
            Err(Unsafe::GitDirectory)
        } else {
            Err(Unsafe::TrailingDotOrSpace)
        };
    }
    // `git~1` is the 8.3 short name of `.git` on NTFS.
    if component.eq_ignore_ascii_case("git~1") {
        return Err(Unsafe::GitDirectory);
    }
    let stem = component.split('.').next().unwrap_or(component);
    const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];
    let upper = stem.trim_end().to_ascii_uppercase();
    let numbered = |prefix: &str| {
        upper
            .strip_prefix(prefix)
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
    };
    if RESERVED.contains(&upper.as_str()) || numbered("COM") || numbered("LPT") {
        return Err(Unsafe::ReservedName);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_paths_pass_everywhere() {
        for path in [
            "a",
            "src/main.rs",
            "dir/.hidden",
            ".github/workflows/ci.yml",
            ".gitignore",
            ".gitattributes",
            "a b/c d.txt",
            "ünï/çödé.txt",
            "dir/.git-keep",
            "x/gitx",
        ] {
            assert_eq!(check_for(path, false), Ok(()), "{path}");
            assert_eq!(check_for(path, true), Ok(()), "{path} on windows");
        }
    }

    #[test]
    fn structural_problems_are_refused_on_every_platform() {
        let cases = [
            ("", Unsafe::Empty),
            ("/etc/passwd", Unsafe::Absolute),
            ("../x", Unsafe::BadComponent),
            ("a/../x", Unsafe::BadComponent),
            ("a//b", Unsafe::BadComponent),
            ("a/./b", Unsafe::BadComponent),
            ("a/", Unsafe::BadComponent),
            (".", Unsafe::BadComponent),
            ("..", Unsafe::BadComponent),
            (".git/config", Unsafe::GitDirectory),
            ("a/.GIT/hooks/pre-commit", Unsafe::GitDirectory),
            ("a/.Git", Unsafe::GitDirectory),
            ("a\0b", Unsafe::Nul),
        ];
        for (path, expected) in cases {
            for windows in [false, true] {
                assert_eq!(check_for(path, windows), Err(expected), "{path:?}");
            }
        }
    }

    #[test]
    fn windows_rules_apply_only_when_asked() {
        let cases = [
            ("CON", Unsafe::ReservedName),
            ("dir/nul.txt", Unsafe::ReservedName),
            ("aux", Unsafe::ReservedName),
            ("COM1", Unsafe::ReservedName),
            ("lpt9.log", Unsafe::ReservedName),
            ("a:b", Unsafe::ForbiddenCharacter),
            ("a\\b", Unsafe::ForbiddenCharacter),
            ("what?", Unsafe::ForbiddenCharacter),
            ("name.", Unsafe::TrailingDotOrSpace),
            ("name ", Unsafe::TrailingDotOrSpace),
            (".git.", Unsafe::GitDirectory),
            ("GIT~1/config", Unsafe::GitDirectory),
        ];
        for (path, expected) in cases {
            assert_eq!(check_for(path, true), Err(expected), "{path:?}");
            assert_eq!(check_for(path, false), Ok(()), "{path:?} on unix");
        }
    }

    #[test]
    fn near_reserved_names_are_fine_on_windows() {
        for path in ["COM0", "COM10", "CONSOLE", "nulled.txt", "lpt", "auxiliary"] {
            assert_eq!(check_for(path, true), Ok(()), "{path}");
        }
    }
}
