//! Which lines of a merged file are conflict-marker lines (spec 16.1, rules 37, 55).

use super::lines;

/// Flags, per line of `standard`, whether the line is a conflict marker.
///
/// `standard` is the file as the apply writes it; `wide` is the same `git merge-file` run with
/// `--marker-size=31`. Content lines are identical in both and marker lines differ, so line
/// `i` is a marker exactly when the two differ. Different line counts give `None` (no line is
/// marked) and a warning.
pub fn flags(standard: &[u8], wide: &[u8]) -> Option<Vec<bool>> {
    let a = lines::split(standard);
    let b = lines::split(wide);
    if a.len() != b.len() {
        tracing::warn!(
            standard = a.len(),
            wide = b.len(),
            "conflict marker runs differ in line count; no line is marked"
        );
        return None;
    }
    Some(a.iter().zip(&b).map(|(x, y)| x != y).collect())
}
