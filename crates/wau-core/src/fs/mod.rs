//! Minimal filesystem safety helpers shared across `wau-core`.
//!
//! Removed content is moved into a temp "trash" location by default rather
//! than hard-deleted ([`Removal`]). This is the only safety net for
//! destructive operations — there is no SavedVariables backup/restore feature.

use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(test)]
mod tests;

/// What [`remove`] does with what it removes: config.toml's `[removal] trash`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Removal {
    /// Move it out of the way with [`trash`] (the default).
    #[default]
    Trash,
    /// Delete it outright. No copy and no `/tmp` usage, but no way back either.
    Delete,
}

/// Removes `path` (a file, a directory, or a symlink, which is removed rather than its
/// target) the way `removal` says.
pub fn remove(path: &Path, removal: Removal) -> std::io::Result<()> {
    match removal {
        Removal::Trash => trash(path).map(drop),
        Removal::Delete => {
            if std::fs::symlink_metadata(path)?.is_dir() {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            }
        }
    }
}

/// Moves `path` into a unique subdirectory of the system temp dir instead of
/// deleting it, returning the new location. `path` may be a file or directory.
///
/// No OS trash-can integration — every platform gets the same temp-dir
/// move. The system temp dir is frequently on a different filesystem than
/// `path` (e.g. the addon directory lives on a separate drive/mount), so a
/// plain `rename` can fail with a cross-device error; when that happens this
/// falls back to a recursive copy followed by removing the original, and
/// only ever removes the original after the copy has fully succeeded.
pub fn trash(path: &Path) -> std::io::Result<PathBuf> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "unnamed".to_owned());

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let dest_dir = trash_root().join(format!("deleted-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dest_dir)?;

    let dest = dest_dir.join(&name);
    if let Err(err) = std::fs::rename(path, &dest) {
        if err.kind() != std::io::ErrorKind::CrossesDevices {
            return Err(err);
        }
        if path.is_dir() {
            copy_dir_recursive(path, &dest)?;
            std::fs::remove_dir_all(path)?;
        } else {
            std::fs::copy(path, &dest)?;
            std::fs::remove_file(path)?;
        }
    }
    Ok(dest)
}

/// Where [`trash`] moves things: `<temp dir>/wauT`.
#[cfg(not(test))]
fn trash_root() -> PathBuf {
    std::env::temp_dir().join("wauT")
}

#[cfg(test)]
thread_local! {
    static TEST_TRASH_ROOT: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Tests trash into a directory of their own (see [`set_test_trash_root`]): the real
/// `<temp dir>/wauT` would collect a dozen directories on every test run.
#[cfg(test)]
fn trash_root() -> PathBuf {
    TEST_TRASH_ROOT
        .with(|root| root.borrow().clone())
        .expect("a test that trashes files must call fs::set_test_trash_root first")
}

/// Points [`trash`] at `root` for the rest of this thread (one test).
#[cfg(test)]
pub(crate) fn set_test_trash_root(root: &Path) {
    TEST_TRASH_ROOT.with(|slot| *slot.borrow_mut() = Some(root.to_owned()));
}

fn copy_dir_recursive(src: &Path, dest: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dest)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let dest_path = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &dest_path)?;
        } else {
            std::fs::copy(entry.path(), &dest_path)?;
        }
    }
    Ok(())
}

/// Whether `path` is strictly inside `root` (not equal to it) once both are
/// resolved to their canonical form. Used as a last line of defence before a
/// destructive operation on a path derived from untrusted or
/// possibly-corrupted data (e.g. an addon folder name read back out of the
/// lock file) — it must never resolve to `root` itself or something outside
/// it.
pub fn is_within(root: &Path, path: &Path) -> bool {
    let (Ok(root), Ok(path)) = (root.canonicalize(), path.canonicalize()) else {
        return false;
    };
    path != root && path.starts_with(&root)
}
