//! Global and per-profile configuration.
//!
//! Two independent TOML documents: a **global config** (`config.toml`:
//! logging, cache path, provider API keys) and one **profile config** per WoW
//! installation (`profiles/<name>/profile.toml`, alongside its sibling
//! `profiles/<name>/lock.toml` — the installed-package lock file, see
//! [`crate::lockfile`]). No environment variables are ever read —
//! everything comes from these files or their built-in defaults; config/cache
//! base dirs are resolved via platform-conventional locations (the `dirs`
//! crate) by default. Both can be pointed at an explicit path instead
//! ([`GlobalConfig::read_from`], [`ProfileConfig::read_from_path`]) — the
//! CLI's `--config`/`--profile` flags use this, mainly so integration tests
//! can run against an isolated fixture location rather than the real
//! platform config dir.

use std::{
    fmt, fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    fs::Removal,
    model::{
        Flavour, ProductInfo, extract_installation_dir_from_addon_dir, infer_product_from_addon_dir,
    },
};

#[cfg(test)]
mod tests;

const APP_NAME: &str = "wau";

// ============================================================================
// Errors
// ============================================================================

/// A config or profile that couldn't be read, written or used.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// No config at `path`.
    #[error("config not found at {path}")]
    NotFound {
        /// Where it was looked for.
        path: PathBuf,
    },

    /// Reading or writing a file failed.
    #[error("IO: {0}")]
    Io(#[from] std::io::Error),

    /// A file isn't valid TOML or doesn't match the schema.
    #[error("TOML: {0}")]
    TomlDe(#[from] toml::de::Error),

    /// A config couldn't be serialised.
    #[error("TOML: {0}")]
    TomlSer(#[from] toml::ser::Error),

    /// A profile's name is empty.
    #[error("profile name must not be empty")]
    EmptyProfileName,

    /// A profile's addon directory can't be written to.
    #[error("'{}' is not a writable directory", .path.display())]
    AddonDirNotWritable {
        /// The directory.
        path: PathBuf,
    },

    /// The flavour can't be told from the addon directory, and the profile sets none.
    #[error("game flavour cannot be detected for '{}'; set flavour", .path.display())]
    NoFlavourDetected {
        /// The addon directory.
        path: PathBuf,
    },

    /// No profile is configured.
    #[error("no profile configured")]
    NoProfilesConfigured,

    /// Several profiles are configured and none was named.
    #[error("multiple profiles configured: {}", .available.join(", "))]
    AmbiguousProfile {
        /// The configured profiles' names.
        available: Vec<String>,
    },

    #[error(
        "{} declares profile = {declared:?}, but its directory is named {directory:?} — every \
         path (lock file included) is derived from the `profile` field, not the directory name, \
         so a mismatch silently redirects reads/writes to a *different* profile's storage; fix \
         `profile` in the file (or rename the directory) so they match",
        path.display()
    )]
    /// A profile's `profile` field doesn't match its directory's name.
    ProfileNameMismatch {
        /// The directory's name.
        directory: String,
        /// The `profile` field.
        declared: String,
        /// The profile file.
        path: PathBuf,
    },
}

// ============================================================================
// Secrets
// ============================================================================

/// A config value that should never be printed in the clear. Serializes
/// (file I/O) as plain text — tokens are stored unencrypted on disk — but
/// `Debug`/`Display` always redact, so an accidental `{:?}`/`{}` elsewhere
/// in the app can't leak it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretString(String);

impl SecretString {
    /// Wraps a secret.
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    /// The secret itself, for the one place that sends it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretString(\"{}\")", REDACTED)
    }
}

impl fmt::Display for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(REDACTED)
    }
}

const REDACTED: &str = "**********";

// ============================================================================
// Log level
// ============================================================================

/// `[logging].level` in `config.toml` — the sole source of log verbosity (no
/// `-v` CLI flag, no `$RUST_LOG`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogLevel {
    /// Errors only.
    Error,
    /// Warnings and errors.
    #[default]
    Warn,
    /// What wau does, and the above.
    Info,
    /// Detail for debugging.
    Debug,
    /// Everything.
    Trace,
}

impl LogLevel {
    /// The level as `config.toml` spells it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        }
    }

    /// Parses a level as `config.toml` spells it.
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "error" => Some(Self::Error),
            "warn" | "warning" => Some(Self::Warn),
            "info" => Some(Self::Info),
            "debug" => Some(Self::Debug),
            "trace" => Some(Self::Trace),
            _ => None,
        }
    }
}

impl fmt::Display for LogLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for LogLevel {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for LogLevel {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown log level '{s}'")))
    }
}

// ============================================================================
// Dirs
// ============================================================================

/// The base locations `GlobalConfig` resolves eagerly: `config` (fixed,
/// platform-conventional, holds `config.toml` + `profiles/`) and `cache`
/// (platform-conventional default, overridable via `[paths].cache`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Dirs {
    /// Where caches go.
    pub cache: PathBuf,
    /// Where `config.toml` and `profiles/` are.
    pub config: PathBuf,
}

/// The platform's base directories, as the frontend finds them (`dirs` on the
/// desktop): wau-core never looks them up itself. A missing one falls back to the
/// working directory; a missing `home` leaves `~` paths as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlatformDirs {
    /// The config base (`~/.config` on Linux); wau's is its `wau` subfolder.
    pub config: Option<PathBuf>,
    /// The cache base (`~/.cache` on Linux); wau's is its `wau` subfolder.
    pub cache: Option<PathBuf>,
    /// The home directory, which `~` stands for in paths from the config.
    pub home: Option<PathBuf>,
}

impl Dirs {
    fn default_dirs(platform: &PlatformDirs, cache_override: Option<PathBuf>) -> Self {
        Self {
            cache: cache_override.unwrap_or_else(|| cache_dir(platform)),
            config: config_dir(platform),
        }
    }

    fn ensure(&self) -> std::io::Result<()> {
        fs::create_dir_all(&self.cache)?;
        fs::create_dir_all(&self.config)?;
        Ok(())
    }
}

/// Platform-conventional config base (e.g. `~/.config/wau` on Linux), under
/// the platform's config directory. [`GlobalConfig::read_from`] can point at a
/// different config file entirely, in which case this default is never consulted.
fn config_dir(platform: &PlatformDirs) -> PathBuf {
    platform
        .config
        .as_ref()
        .map(|d| d.join(APP_NAME))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Platform-conventional cache base (e.g. `~/.cache/wau` on Linux); the
/// default when `[paths].cache` isn't set.
fn cache_dir(platform: &PlatformDirs) -> PathBuf {
    platform
        .cache
        .as_ref()
        .map(|d| d.join(APP_NAME))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `~` and `~/rest` under `home`; any other path, or no `home`, as it is.
fn expand_tilde(path: PathBuf, home: Option<&Path>) -> PathBuf {
    let s = path.to_string_lossy().into_owned();
    if s == "~" {
        return home.map(Path::to_path_buf).unwrap_or(path);
    }
    if let Some(rest) = s.strip_prefix("~/")
        && let Some(home) = home
    {
        return home.join(rest);
    }
    path
}

fn is_writable_dir(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let probe = path.join(format!(".wau-write-probe-{}", std::process::id()));
    match fs::File::create(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

// ============================================================================
// GlobalConfig
// ============================================================================

/// The sources' credentials, from `[providers]`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccessTokens {
    /// The CurseForge (CFCore) API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfcore: Option<SecretString>,
    /// The GitHub token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<SecretString>,
    /// The Wago Addons API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wago_addons: Option<SecretString>,
}

/// How the `github` source makes its requests: either it throws them
/// directly (optionally bearing [`AccessTokens::github`] as a bearer
/// token, same as every other provider), or it shells out to the system
/// `gh` CLI, which carries its own auth (`gh auth login`) instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GitHubHandler {
    /// Direct requests, with the token if one is set.
    #[default]
    Token,
    /// Through the `gh` CLI and its own login.
    Gh,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LoggingConfigFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    level: Option<LogLevel>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PathsConfigFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cache: Option<PathBuf>,
}

/// `[removal]` — `trash = false` deletes removed and replaced addon folders outright
/// instead of moving them to the trash (`<temp dir>/wauT`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RemovalConfigFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trash: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProviderConfigFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_key: Option<SecretString>,
}

/// `[providers.github]` — same `api_key` every provider has, plus
/// `handler` to opt into the `gh`-CLI request path instead.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GitHubProviderConfigFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_key: Option<SecretString>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handler: Option<GitHubHandler>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProvidersConfigFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    curseforge: Option<ProviderConfigFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wago: Option<ProviderConfigFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    github: Option<GitHubProviderConfigFile>,
}

/// On-disk shape of `config.toml` — [`Dirs`] are computed, never persisted.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GlobalConfigFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    logging: Option<LoggingConfigFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paths: Option<PathsConfigFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    removal: Option<RemovalConfigFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    providers: Option<ProvidersConfigFile>,
}

/// `config.toml`, read and resolved.
#[derive(Debug, Clone)]
pub struct GlobalConfig {
    /// How verbose the logs are.
    pub log_level: LogLevel,
    /// The sources' credentials.
    pub access_tokens: AccessTokens,
    /// How the `github` source makes its requests.
    pub github_handler: GitHubHandler,
    /// Where the config and the caches are.
    pub dirs: Dirs,
    /// `[removal] trash`: trash removed addon folders (the default) or delete them.
    pub removal: Removal,
    /// Set only by [`Self::read_from`] with an explicit path; makes
    /// [`Self::config_file_path`] return that exact path instead of
    /// reconstructing it from `dirs.config`.
    config_path_override: Option<PathBuf>,
    /// What `~` stands for in the profiles' paths.
    home: Option<PathBuf>,
}

impl GlobalConfig {
    /// Built-in defaults under `platform`'s directories — no disk read.
    pub fn defaults(platform: &PlatformDirs) -> Self {
        Self::from_file(GlobalConfigFile::default(), platform)
    }

    fn from_file(file: GlobalConfigFile, platform: &PlatformDirs) -> Self {
        let log_level = file.logging.and_then(|l| l.level).unwrap_or_default();

        let cache_override = file
            .paths
            .and_then(|p| p.cache)
            .map(|p| expand_tilde(p, platform.home.as_deref()));
        let removal = match file.removal.and_then(|r| r.trash) {
            Some(false) => Removal::Delete,
            Some(true) | None => Removal::Trash,
        };

        let providers = file.providers.unwrap_or_default();
        let github_provider = providers.github.unwrap_or_default();
        let access_tokens = AccessTokens {
            cfcore: providers.curseforge.and_then(|p| p.api_key),
            github: github_provider.api_key,
            wago_addons: providers.wago.and_then(|p| p.api_key),
        };
        let github_handler = github_provider.handler.unwrap_or_default();

        GlobalConfig {
            log_level,
            access_tokens,
            github_handler,
            dirs: Dirs::default_dirs(platform, cache_override),
            removal,
            config_path_override: None,
            home: platform.home.clone(),
        }
    }

    /// Where `config.toml` is.
    pub fn config_file_path(&self) -> PathBuf {
        self.config_path_override
            .clone()
            .unwrap_or_else(|| self.dirs.config.join("config.toml"))
    }

    /// Reads `config.toml` from the platform-conventional config dir
    /// (built-in defaults if absent). Equivalent to `read_from(None, platform)`.
    pub fn read(platform: &PlatformDirs) -> Result<Self, ConfigError> {
        Self::read_from(None, platform)
    }

    /// Reads `config.toml`, optionally from an explicit `path` instead of
    /// the platform-conventional config dir (built-in defaults if absent
    /// either way). When `path` is given, `dirs.config` becomes its parent
    /// directory — so `profiles/` is resolved as its sibling — and
    /// [`Self::config_file_path`] returns `path` verbatim. Used by the CLI's
    /// `--config` flag, mainly to let integration tests point at an isolated
    /// fixture file rather than the real platform config dir.
    pub fn read_from(path: Option<&Path>, platform: &PlatformDirs) -> Result<Self, ConfigError> {
        let resolved_path = path
            .map(Path::to_path_buf)
            .unwrap_or_else(|| config_dir(platform).join("config.toml"));

        let file = match fs::read_to_string(&resolved_path) {
            Ok(s) => toml::from_str::<GlobalConfigFile>(&s)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => GlobalConfigFile::default(),
            Err(e) => return Err(e.into()),
        };

        let mut config = Self::from_file(file, platform);
        if let Some(p) = path {
            config.dirs.config = p
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            config.config_path_override = Some(p.to_path_buf());
        }
        Ok(config)
    }

    /// Creates the config and cache directories.
    pub fn ensure_dirs(&self) -> Result<(), ConfigError> {
        self.dirs.ensure()?;
        Ok(())
    }

    /// Writes `config.toml`.
    pub fn write(&self) -> Result<(), ConfigError> {
        self.ensure_dirs()?;
        let file =
            GlobalConfigFile {
                logging: Some(LoggingConfigFile {
                    level: Some(self.log_level),
                }),
                paths: Some(PathsConfigFile {
                    cache: Some(self.dirs.cache.clone()),
                }),
                removal: (self.removal == Removal::Delete)
                    .then_some(RemovalConfigFile { trash: Some(false) }),
                providers: Some(ProvidersConfigFile {
                    curseforge: self.access_tokens.cfcore.clone().map(|api_key| {
                        ProviderConfigFile {
                            api_key: Some(api_key),
                        }
                    }),
                    wago: self.access_tokens.wago_addons.clone().map(|api_key| {
                        ProviderConfigFile {
                            api_key: Some(api_key),
                        }
                    }),
                    github: {
                        let api_key = self.access_tokens.github.clone();
                        let handler = (self.github_handler != GitHubHandler::default())
                            .then_some(self.github_handler);
                        (api_key.is_some() || handler.is_some())
                            .then_some(GitHubProviderConfigFile { api_key, handler })
                    },
                }),
            };
        fs::write(self.config_file_path(), toml::to_string_pretty(&file)?)?;
        Ok(())
    }
}

// ============================================================================
// ProfileConfig
// ============================================================================

/// The WoW client a profile targets: either auto-detected from `addon_dir`'s
/// install-directory subfolder name, or forced via `flavour_override`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstalledProduct {
    /// Detected from the install directory's name.
    Known(&'static ProductInfo),
    /// Set by the profile's `flavour`.
    Overridden(Flavour),
}

impl InstalledProduct {
    /// The flavour it plays.
    pub fn flavour(self) -> Flavour {
        match self {
            Self::Known(p) => p.flavour,
            Self::Overridden(f) => f,
        }
    }
}

/// On-disk shape of `profiles/<name>/profile.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileConfigFile {
    profile: String,
    path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    flavour: Option<Flavour>,
}

/// One WoW installation's config: which profile, which `Interface/AddOns`
/// directory, and (implicitly) its own `lock.toml` (see [`ProfileConfig::lock_file_path`]).
#[derive(Debug, Clone)]
pub struct ProfileConfig {
    /// The global config it belongs to.
    pub global_config: GlobalConfig,
    /// The profile's name.
    pub profile: String,
    /// Its `Interface/AddOns` directory.
    pub addon_dir: PathBuf,
    /// The flavour the profile sets, if any.
    pub flavour_override: Option<Flavour>,
    /// The WoW client it targets.
    pub product: InstalledProduct,
    /// Set only by [`Self::read_from_path`]; makes [`Self::config_file_path`]
    /// return that exact path and [`Self::lock_file_path`] a `lock.toml`
    /// sibling, instead of deriving both from `profile`/`profiles_dir_path`.
    config_path_override: Option<PathBuf>,
}

const PROFILE_FILE_NAME: &str = "profile.toml";
const LOCK_FILE_NAME: &str = "lock.toml";

fn profiles_dir_path(global_config: &GlobalConfig) -> PathBuf {
    global_config.dirs.config.join("profiles")
}

/// Each profile owns a subdirectory named after it (`profiles/<name>/`), so
/// unrelated per-profile files (config, lock file, ...) stay grouped instead
/// of colliding by filename in a single flat `profiles/` dir.
fn profile_dir_path(global_config: &GlobalConfig, profile: &str) -> PathBuf {
    profiles_dir_path(global_config).join(profile)
}

fn profile_config_file_path(global_config: &GlobalConfig, profile: &str) -> PathBuf {
    profile_dir_path(global_config, profile).join(PROFILE_FILE_NAME)
}

fn profile_lock_file_path(global_config: &GlobalConfig, profile: &str) -> PathBuf {
    profile_dir_path(global_config, profile).join(LOCK_FILE_NAME)
}

impl ProfileConfig {
    /// A profile for `addon_dir`, which must be a writable directory. Without
    /// `flavour_override` the flavour is detected from the install directory's name.
    pub fn new(
        global_config: GlobalConfig,
        profile: impl Into<String>,
        addon_dir: impl Into<PathBuf>,
        flavour_override: Option<Flavour>,
    ) -> Result<Self, ConfigError> {
        let profile = profile.into().trim().to_owned();
        if profile.is_empty() {
            return Err(ConfigError::EmptyProfileName);
        }

        let addon_dir = expand_tilde(addon_dir.into(), global_config.home.as_deref());
        if !is_writable_dir(&addon_dir) {
            return Err(ConfigError::AddonDirNotWritable { path: addon_dir });
        }

        let product = match flavour_override {
            Some(f) => InstalledProduct::Overridden(f),
            None => {
                let info = infer_product_from_addon_dir(&addon_dir).ok_or_else(|| {
                    ConfigError::NoFlavourDetected {
                        path: addon_dir.clone(),
                    }
                })?;
                InstalledProduct::Known(info)
            }
        };

        Ok(ProfileConfig {
            global_config,
            profile,
            addon_dir,
            flavour_override,
            product,
            config_path_override: None,
        })
    }

    /// Makes [`Self::config_file_path`] resolve to `path` and
    /// [`Self::lock_file_path`] to a `lock.toml` sibling of it, instead of
    /// the name-based `profiles/<profile>/*` layout. Used when bootstrapping
    /// a new profile from a `--profile` value that looked like a path (see
    /// `wau::ctx::new_profile`).
    pub fn with_path_override(mut self, path: impl Into<PathBuf>) -> Self {
        self.config_path_override = Some(path.into());
        self
    }

    /// Reads `profiles/<profile>/profile.toml` by name inside
    /// `global_config`'s config dir.
    pub fn read(global_config: GlobalConfig, profile: &str) -> Result<Self, ConfigError> {
        let path = profile_config_file_path(&global_config, profile);
        let loaded = Self::read_toml_at(global_config, &path, None)?;
        // `read_toml_at` trusts the file's own `profile` field for every
        // path it derives (lock file included) — verify it actually
        // matches the directory this file was looked up by, so a
        // hand-edited (e.g. copy-pasted) mismatch fails loudly here instead
        // of silently reading/writing a *different* profile's lock file.
        if loaded.profile != profile {
            return Err(ConfigError::ProfileNameMismatch {
                directory: profile.to_owned(),
                declared: loaded.profile,
                path,
            });
        }
        Ok(loaded)
    }

    /// Reads the one configured profile — for callers with no explicit name
    /// to resolve against (no implicit "default"-named profile). Errors with
    /// [`ConfigError::NoProfilesConfigured`]/[`ConfigError::AmbiguousProfile`]
    /// if zero or multiple profiles exist; callers that already know which
    /// profile they want should go through [`Self::read`]/
    /// [`Self::read_from_path`] instead.
    pub fn read_sole(global_config: GlobalConfig) -> Result<Self, ConfigError> {
        let names = Self::iter_profiles(&global_config);
        match names.as_slice() {
            [] => Err(ConfigError::NoProfilesConfigured),
            [only] => Self::read(global_config, only),
            _ => Err(ConfigError::AmbiguousProfile { available: names }),
        }
    }

    /// Reads a profile config directly from `path`, bypassing name-based
    /// lookup inside `global_config`'s `profiles/` dir entirely. Used by the
    /// CLI's `--profile` flag when given a path instead of a name, mainly so
    /// integration tests can point at a fixture file in an arbitrary
    /// location. [`Self::lock_file_path`] resolves to a `lock.toml` sibling
    /// of `path`, colocating the lock file with the fixture rather than
    /// assuming a `profiles/` layout.
    pub fn read_from_path(
        global_config: GlobalConfig,
        path: impl Into<PathBuf>,
    ) -> Result<Self, ConfigError> {
        let path = path.into();
        Self::read_toml_at(global_config, &path, Some(path.clone()))
    }

    fn read_toml_at(
        global_config: GlobalConfig,
        path: &Path,
        path_override: Option<PathBuf>,
    ) -> Result<Self, ConfigError> {
        let s = fs::read_to_string(path).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                ConfigError::NotFound {
                    path: path.to_path_buf(),
                }
            } else {
                ConfigError::Io(e)
            }
        })?;
        let file: ProfileConfigFile = toml::from_str(&s)?;
        let mut profile = Self::new(global_config, file.profile, file.path, file.flavour)?;
        profile.config_path_override = path_override;
        Ok(profile)
    }

    /// Every configured profile name (`profiles/<name>/profile.toml`), sorted.
    pub fn iter_profiles(global_config: &GlobalConfig) -> Vec<String> {
        let Ok(entries) = fs::read_dir(profiles_dir_path(global_config)) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|e| e.path().join(PROFILE_FILE_NAME).is_file())
            .filter_map(|e| e.file_name().to_str().map(str::to_owned))
            .collect();
        names.sort();
        names
    }

    /// Installation directories already covered by a configured profile
    /// (best-effort: reads just the raw `path` value from each profile's
    /// TOML, unexpanded).
    pub fn iter_profile_installations(global_config: &GlobalConfig) -> Vec<PathBuf> {
        Self::iter_profiles(global_config)
            .into_iter()
            .filter_map(|name| {
                let path = profile_config_file_path(global_config, &name);
                let s = fs::read_to_string(&path).ok()?;
                let file: ProfileConfigFile = toml::from_str(&s).ok()?;
                extract_installation_dir_from_addon_dir(&file.path)
            })
            .collect()
    }

    /// Where the profile's `profile.toml` is.
    pub fn config_file_path(&self) -> PathBuf {
        self.config_path_override
            .clone()
            .unwrap_or_else(|| profile_config_file_path(&self.global_config, &self.profile))
    }

    /// The installed-package lock file (see [`crate::lockfile`]) — always a
    /// `lock.toml` sibling of [`Self::config_file_path`], whether that's the
    /// name-based `profiles/<profile>/profile.toml` or a `--profile` path
    /// override.
    pub fn lock_file_path(&self) -> PathBuf {
        match &self.config_path_override {
            Some(path) => path.with_file_name(LOCK_FILE_NAME),
            None => profile_lock_file_path(&self.global_config, &self.profile),
        }
    }

    /// Creates the profile's directory.
    pub fn ensure_dirs(&self) -> Result<(), ConfigError> {
        let dir = match &self.config_path_override {
            Some(path) => path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(".")),
            None => profile_dir_path(&self.global_config, &self.profile),
        };
        fs::create_dir_all(dir)?;
        Ok(())
    }

    /// Writes `profile.toml`.
    pub fn write(&self) -> Result<(), ConfigError> {
        self.ensure_dirs()?;
        let file = ProfileConfigFile {
            profile: self.profile.clone(),
            path: self.addon_dir.clone(),
            flavour: self.flavour_override,
        };
        fs::write(self.config_file_path(), toml::to_string_pretty(&file)?)?;
        Ok(())
    }

    /// Trashes (or, with `[removal] trash = false`, deletes) the profile's config file and
    /// its sibling `lock.toml`, if any.
    pub fn delete(&self) -> Result<(), ConfigError> {
        let removal = self.global_config.removal;
        crate::fs::remove(&self.config_file_path(), removal)?;
        let lock_path = self.lock_file_path();
        if lock_path.exists() {
            crate::fs::remove(&lock_path, removal)?;
        }
        Ok(())
    }
}
