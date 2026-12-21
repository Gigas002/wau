//! wau's domain and use cases: World of Warcraft addons from their sources (CurseForge,
//! GitHub, Tukui, WoWInterface, Wago, git), the catalogue, matching installed folders,
//! downloading and installing packages, the lock file and the caches. No terminal, no
//! command line: the `wau` binary is the frontend.

pub mod cache;
pub mod catalogue;
pub mod clock;
pub mod config;
pub mod error;
pub mod fs;
pub mod http;
pub mod lockfile;
pub mod matchers;
pub mod model;
pub mod pkg_archives;
pub mod pkg_management;
pub mod progress;
pub mod results;
pub mod sources;
pub mod toc;

pub use error::Error;

/// A result with wau-core's infrastructure [`Error`].
pub type Result<T> = std::result::Result<T, Error>;
