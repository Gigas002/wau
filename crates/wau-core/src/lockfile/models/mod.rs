//! Row-equivalent models for the installed-package lock file.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::model::{Defn, Strategies};

/// Maps to one package's `[package.options]` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PkgOptions {
    /// Resolved ignoring the addon's declared flavours.
    pub any_flavour: bool,
    /// Alpha and beta releases count, not only stable ones.
    pub any_release_type: bool,
    /// Pinned to the installed version.
    pub version_eq: bool,
}

/// One folder a package owns on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkgFolder {
    /// The folder's name under `Interface/AddOns`.
    pub name: String,
}

/// One of a package's dependencies — the *dependency's* id within the same source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkgDep {
    /// The dependency's id within the same source.
    pub id: String,
}

/// One entry from the install-history log (see [`super::LockFile::get_pkg_logged_versions`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkgLoggedVersion {
    /// The version installed.
    pub version: String,
    /// When it was installed.
    pub install_time: Timestamp,
}

/// An installed package: its own fields plus `options` (1:1), `folders`
/// (1:N), and `deps` (1:N) — one `[[package]]` entry in `lock.toml`.
///
/// (De)serializes through `RawPkg` (private, `#[serde(into, from)]`) so the
/// on-disk shape can store `folders`/`deps` as plain string arrays while this
/// type keeps the richer wrapper structs its callers already expect.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(into = "super::RawPkg", from = "super::RawPkg")]
pub struct Pkg {
    /// The source (`curse`, `github`, ...).
    pub source: String,
    /// The source's id for the addon.
    pub id: String,
    /// The URL slug.
    pub slug: String,
    /// The display name.
    pub name: String,
    /// A one-line summary.
    pub description: String,
    /// The addon's page.
    pub url: String,
    /// Where the installed archive came from.
    pub download_url: String,
    /// When the installed release was published.
    pub date_published: Timestamp,
    /// The installed version.
    pub version: String,
    /// Where the release's changelog is.
    pub changelog_url: String,
    /// The strategies it was installed with.
    pub options: PkgOptions,
    /// The folders it owns.
    pub folders: Vec<PkgFolder>,
    /// Its dependencies.
    pub deps: Vec<PkgDep>,
}

impl Pkg {
    /// Reconstructs the [`Defn`] that would resolve back to this installed
    /// package. `pkg_options.version_eq` is just a bool flag — the pinned
    /// version string itself is derived from `self.version` here, since
    /// there's no separate "pinned version" column: pinning means "trust the
    /// currently-installed version."
    pub fn to_defn(&self) -> Defn {
        Defn {
            source: self.source.clone(),
            alias: self.slug.clone(),
            id: Some(self.id.clone()),
            strategies: Strategies {
                any_flavour: self.options.any_flavour,
                any_release_type: self.options.any_release_type,
                version_eq: self.options.version_eq.then(|| self.version.clone()),
            },
        }
    }
}
