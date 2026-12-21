//! Addon zip inspection and extraction.

use std::{collections::HashSet, fs, io, path::Path};

#[cfg(test)]
mod tests;

mod download;

pub use download::{
    DownloadError, DownloadLocks, download_pkg_archive, file_uri_to_path, is_file_uri,
};

/// An archive that couldn't be opened or extracted.
#[derive(Debug, thiserror::Error)]
pub enum ArchiveError {
    /// Reading the archive or writing a folder failed.
    #[error("IO: {0}")]
    Io(#[from] io::Error),
    /// The archive isn't a valid zip.
    #[error("zip: {0}")]
    Zip(#[from] zip::result::ZipError),
}

/// An opened addon archive: the top-level folders it contains, and an
/// [`OpenArchive::extract`] method that unpacks only those folders (nothing
/// else — READMEs, `.github/`, and similar top-level junk are skipped).
pub struct OpenArchive {
    /// The folders at the archive's top level.
    pub top_level_folders: HashSet<String>,
    archive_path: std::path::PathBuf,
}

/// Finds top-level addon folders in a flat list of archive member paths: a
/// member counts when it sits exactly one level deep (`Folder/File.toc`, not
/// nested further) and its filename starts with the folder name and ends in
/// `.toc` (case-insensitive) — matching the WoW convention `MyAddon/MyAddon.toc`.
pub fn find_archive_addon_tocs<'a>(
    names: impl IntoIterator<Item = &'a str>,
) -> Vec<(String, String)> {
    names
        .into_iter()
        .filter_map(|name| {
            if name.matches('/').count() != 1 {
                return None;
            }
            let (head, tail) = name.split_once('/')?;
            if !is_safe_folder_name(head) {
                return None;
            }
            let is_toc = tail.len() >= 4 && tail[tail.len() - 4..].eq_ignore_ascii_case(".toc");
            if is_toc && tail.starts_with(head) {
                Some((name.to_owned(), head.to_owned()))
            } else {
                None
            }
        })
        .collect()
}

/// Whether `name` is safe to use as a single path component for an addon
/// folder — i.e. joining it onto `addon_dir` can't land outside `addon_dir`
/// or resolve to `addon_dir` itself. Archive member names are otherwise
/// untrusted input: a crafted entry like `/x.toc` or `../y.toc` would
/// produce a `head` of `""` or `".."`, which later gets stored as a folder
/// name and joined onto `addon_dir` when installing, updating, or removing
/// the package — silently targeting `addon_dir` or one of its ancestors.
pub fn is_safe_folder_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\'])
}

/// Opens `archive_path` and determines its top-level addon folders, without
/// extracting anything yet.
pub fn open_zip_archive(archive_path: &Path) -> Result<OpenArchive, ArchiveError> {
    let file = fs::File::open(archive_path)?;
    let zip = zip::ZipArchive::new(file)?;
    let names = zip.file_names().collect::<Result<Vec<_>, _>>()?;
    let top_level_folders = find_archive_addon_tocs(names.iter().map(AsRef::as_ref))
        .into_iter()
        .map(|(_, head)| head)
        .collect();
    Ok(OpenArchive {
        top_level_folders,
        archive_path: archive_path.to_owned(),
    })
}

impl OpenArchive {
    /// Extracts every member under [`Self::top_level_folders`] into `dest`,
    /// skipping anything else in the archive. Uses `enclosed_name()` for the
    /// extraction path (rather than the raw member string) to reject
    /// zip-slip path traversal; for well-formed archives this makes no
    /// behavioural difference.
    pub fn extract(&self, dest: &Path) -> Result<(), ArchiveError> {
        let file = fs::File::open(&self.archive_path)?;
        let mut zip = zip::ZipArchive::new(file)?;

        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let Some(enclosed) = entry.enclosed_name() else {
                continue;
            };
            let Some(head) = enclosed.components().next() else {
                continue;
            };
            let head = head.as_os_str().to_string_lossy();
            if !self.top_level_folders.contains(head.as_ref()) {
                continue;
            }

            let out_path = dest.join(&enclosed);
            if entry.is_dir() {
                fs::create_dir_all(&out_path)?;
            } else {
                if let Some(parent) = out_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out_file = fs::File::create(&out_path)?;
                io::copy(&mut entry, &mut out_file)?;
            }
        }

        Ok(())
    }
}
