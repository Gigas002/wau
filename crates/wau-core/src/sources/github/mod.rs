//! GitHub source.
//!
//! Asset selection: when `release.json` is absent and the flavour can't be
//! determined from a `.toc` filename suffix alone, this falls back to
//! downloading the full asset to inspect its `## Interface:` line, rather
//! than a targeted ranged read of just the main `.toc` file's bytes (using
//! the zip central directory's recorded header offsets). Both approaches
//! inspect the same bytes and make the same match/no-match decision — this
//! trades bandwidth for implementation simplicity in the rare case (for
//! typical addon-sized zips) where the initial 25 KB tail read isn't already
//! the whole archive.

mod gh_cli;
#[cfg(test)]
mod tests;

use std::{borrow::Cow, io::Cursor, time::Duration};

use jiff::Timestamp;
use serde::Deserialize;
use url::Url;

use crate::{
    config::{GitHubHandler, SecretString},
    http::{CacheTtl, HttpClient, HttpResponse},
    model::{ChangelogFormat, Defn, Flavour, HeadersIntent, SourceMetadata, Strategy},
    results::{AnyOutcome, Failure, InternalError, ManagerError},
    sources::{PkgCandidate, Resolver},
};

const API_URL: &str = "https://api.github.com";

// ============================================================================
// API response shapes
// ============================================================================

#[derive(Debug, Clone, Deserialize)]
struct GhRepo {
    id: u64,
    full_name: String,
    name: String,
    description: Option<String>,
    html_url: String,
}

#[derive(Debug, Clone, Deserialize)]
struct GhRelease {
    tag_name: String,
    published_at: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
    #[serde(default)]
    body: String,
    draft: bool,
    prerelease: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct GhAsset {
    url: String,
    name: String,
    content_type: String,
    state: String,
}

/// GitHub's `/releases` endpoint returns an array for the "recent releases"
/// query, but `/releases/tags/{tag}` returns a single object — both hit the
/// same call site here depending on whether `version_eq` is pinned.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum GhReleasesResponse {
    Many(Vec<GhRelease>),
    One(GhRelease),
}

#[derive(Debug, Deserialize)]
struct PackagerReleaseJson {
    releases: Vec<PackagerRelease>,
}

#[derive(Debug, Deserialize)]
struct PackagerRelease {
    filename: String,
    nolib: bool,
    metadata: Vec<PackagerMetadata>,
}

#[derive(Debug, Deserialize)]
struct PackagerMetadata {
    flavor: String,
    interface: u32,
}

/// `_PackagerReleaseJsonFlavor`.
fn packager_flavor(flavour: Flavour) -> &'static str {
    match flavour {
        Flavour::Mainline => "mainline",
        Flavour::Forever => "forever",
        Flavour::VanillaClassic => "classic",
        Flavour::TbcClassic => "bcc",
        Flavour::WrathClassic => "wrath",
        Flavour::TitanClassic => "titan",
        Flavour::CataClassic => "cata",
        Flavour::MistsClassic => "mists",
    }
}

fn is_numeric(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// Separates a repo from a release-tag prefix in an alias or id:
/// `owner/repo@<prefix>` (alias) or `<repo id>@<prefix>` (lock id). GitHub
/// owner and repository names can't contain `@`, so an alias without one
/// is unaffected.
const TAG_PREFIX_SEP: char = '@';

/// Releases fetched per page when searching for a tag prefix.
const PREFIX_PAGE_SIZE: usize = 100;

/// Upper bound on pages fetched when searching for a tag prefix, so a repo
/// whose prefixed stream has gone quiet can't page through its whole history.
const PREFIX_MAX_PAGES: usize = 10;

/// Splits `s` into its repo part and an optional (non-empty) release-tag
/// prefix. See [`TAG_PREFIX_SEP`].
fn split_tag_prefix(s: &str) -> (&str, Option<&str>) {
    match s.split_once(TAG_PREFIX_SEP) {
        Some((repo, prefix)) if !prefix.is_empty() => (repo, Some(prefix)),
        Some((repo, _)) => (repo, None),
        None => (s, None),
    }
}

fn parse_iso_datetime(s: &str) -> Result<Timestamp, Failure> {
    s.parse::<Timestamp>()
        .map_err(|e| InternalError::new(e).into())
}

/// `{sep}{suffix}.toc` (lowercased) for every TOC suffix a flavour accepts —
/// `matchers.NORMALISED_FLAVOUR_TOC_EXTENSIONS`'s entry for one flavour,
/// derived here from `Flavour::toc_suffixes` (built in an earlier phase)
/// rather than waiting on the `matchers` module.
fn normalised_toc_extensions(flavour: Flavour) -> Vec<String> {
    flavour
        .toc_suffixes()
        .iter()
        .flat_map(|suffix| ['-', '_'].map(|sep| format!("{sep}{suffix}.toc").to_lowercase()))
        .collect()
}

fn all_toc_extensions() -> Vec<String> {
    Flavour::ALL
        .iter()
        .flat_map(|f| normalised_toc_extensions(*f))
        .collect()
}

/// The end of a remote file: `data` holds its bytes from `start` to the end, and reads before
/// `start` see zeros. Lets `zip` read a 25 KB ranged tail as though it had the whole file,
/// without allocating the file's full size (which the server's `Content-Range` dictates).
#[derive(Clone)]
struct ZipTail {
    start: u64,
    data: Vec<u8>,
    pos: u64,
}

impl ZipTail {
    fn complete(data: Vec<u8>) -> Self {
        Self {
            start: 0,
            data,
            pos: 0,
        }
    }

    /// Whether `data` is the whole file, so every entry's content can be read.
    fn is_complete(&self) -> bool {
        self.start == 0
    }

    fn len(&self) -> u64 {
        self.start + self.data.len() as u64
    }
}

impl std::io::Read for ZipTail {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = if self.pos < self.start {
            let n = buf
                .len()
                .min(usize::try_from(self.start - self.pos).unwrap_or(usize::MAX));
            buf[..n].fill(0);
            n
        } else {
            let offset = usize::try_from(self.pos - self.start).unwrap_or(usize::MAX);
            let rest = self.data.get(offset..).unwrap_or_default();
            let n = buf.len().min(rest.len());
            buf[..n].copy_from_slice(&rest[..n]);
            n
        };
        self.pos += n as u64;
        Ok(n)
    }
}

impl std::io::Seek for ZipTail {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        let target = match pos {
            std::io::SeekFrom::Start(n) => Some(n),
            std::io::SeekFrom::End(n) => self.len().checked_add_signed(n),
            std::io::SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        };
        self.pos = target.ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "seek before the start of the file",
            )
        })?;
        Ok(self.pos)
    }
}

fn content_range_total(headers: &[(String, String)]) -> Option<u64> {
    let (_, value) = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-range"))?;
    value.rsplit('/').next()?.trim().parse().ok()
}

// ============================================================================
// Resolver
// ============================================================================

/// The `github` source: releases of GitHub repositories.
pub struct GitHubResolver {
    token: Option<SecretString>,
    handler: GitHubHandler,
    /// Overridable only in tests (mockito needs a local base URL); the real
    /// resolver always targets the actual GitHub API.
    #[cfg(test)]
    api_url: Option<String>,
}

impl GitHubResolver {
    /// With an optional token, making its requests as `handler` says.
    pub fn new(token: Option<SecretString>, handler: GitHubHandler) -> Self {
        Self {
            token,
            handler,
            #[cfg(test)]
            api_url: None,
        }
    }

    #[cfg(test)]
    fn new_with_api_url(
        token: Option<SecretString>,
        handler: GitHubHandler,
        api_url: String,
    ) -> Self {
        Self {
            token,
            handler,
            api_url: Some(api_url),
        }
    }

    fn api_base(&self) -> &str {
        #[cfg(test)]
        return self.api_url.as_deref().unwrap_or(API_URL);
        #[cfg(not(test))]
        return API_URL;
    }

    fn headers(&self, intent: HeadersIntent) -> Vec<(String, String)> {
        Resolver::make_request_headers(self, intent)
    }

    /// Dispatches a GET through the request path [`Self::handler`] selects:
    /// [`GitHubHandler::Gh`] shells out to the system `gh` CLI (its own
    /// auth, no client-side token); [`GitHubHandler::Token`] throws the
    /// request directly, `headers` already carrying `Authorization` if a
    /// token was configured (see [`Resolver::make_request_headers`]).
    async fn fetch(
        &self,
        http: &HttpClient,
        url: &str,
        headers: &[(&str, &str)],
        ttl: CacheTtl,
    ) -> AnyOutcome<HttpResponse> {
        match self.handler {
            GitHubHandler::Gh => gh_cli::get(http, url, headers, ttl).await,
            GitHubHandler::Token => Ok(http.get(url, headers, ttl).await?),
        }
    }

    /// Fetches one `/releases` page or a `/releases/tags/{tag}` object.
    async fn fetch_releases(
        &self,
        http: &HttpClient,
        headers: &[(&str, &str)],
        release_url: &str,
    ) -> AnyOutcome<Vec<GhRelease>> {
        let releases_response = self
            .fetch(
                http,
                release_url,
                headers,
                CacheTtl::For(Duration::from_secs(5 * 60)),
            )
            .await?;
        if releases_response.status == 404 {
            return Err(ManagerError::PkgFilesMissing {
                reason: "no releases found".to_owned(),
            }
            .into());
        }
        if !(200..300).contains(&releases_response.status) {
            return Err(InternalError::new(format!(
                "HTTP {} for {release_url}",
                releases_response.status
            ))
            .into());
        }

        Ok(match serde_json::from_slice(&releases_response.body)? {
            GhReleasesResponse::Many(releases) => releases,
            GhReleasesResponse::One(release) => vec![release],
        })
    }

    /// Releases whose tag starts with `prefix`, for a repo that publishes
    /// several addons as separately tagged release streams.
    ///
    /// A pinned `version_eq` must itself carry the prefix and is fetched
    /// directly. Otherwise pages through `/releases` (newest first) until it
    /// has a release the caller's pre-release filter will keep, the history
    /// runs out, or [`PREFIX_MAX_PAGES`] is reached.
    async fn fetch_prefixed_releases(
        &self,
        http: &HttpClient,
        headers: &[(&str, &str)],
        repo_url: &str,
        prefix: &str,
        defn: &Defn,
    ) -> AnyOutcome<Vec<GhRelease>> {
        if let Some(v) = defn.strategies.version_eq.as_deref() {
            if !v.starts_with(prefix) {
                return Err(ManagerError::PkgFilesNotMatching {
                    strategies: defn.strategies.clone(),
                }
                .into());
            }
            let release_url = format!("{repo_url}/releases/tags/{v}");
            return self.fetch_releases(http, headers, &release_url).await;
        }

        let mut matching = Vec::new();
        for page in 1..=PREFIX_MAX_PAGES {
            let release_url =
                format!("{repo_url}/releases?per_page={PREFIX_PAGE_SIZE}&page={page}");
            let releases = self.fetch_releases(http, headers, &release_url).await?;
            let is_last_page = releases.len() < PREFIX_PAGE_SIZE;
            matching.extend(
                releases
                    .into_iter()
                    .filter(|r| !r.draft && r.tag_name.starts_with(prefix)),
            );
            let has_usable = matching
                .iter()
                .any(|r| defn.strategies.any_release_type || !r.prerelease);
            if has_usable || is_last_page {
                break;
            }
        }
        Ok(matching)
    }

    /// Ranged tail fetch (`bytes=-25000`) for the archive's central
    /// directory, falling back to a full download when the server doesn't
    /// honour the range or the tail alone doesn't parse as a valid zip.
    async fn fetch_tail_or_full(
        &self,
        http: &HttpClient,
        headers: &[(&str, &str)],
        url: &str,
    ) -> AnyOutcome<Option<ZipTail>> {
        let mut range_headers = headers.to_vec();
        range_headers.push(("Range", "bytes=-25000"));

        let response = self
            .fetch(http, url, &range_headers, CacheTtl::Indefinite)
            .await?;

        if response.status == 200 {
            return Ok(Some(ZipTail::complete(response.body)));
        }

        if response.status == 206
            && let Some(total) = content_range_total(&response.headers)
        {
            let mut data = response.body;
            data.truncate(usize::try_from(total).unwrap_or(usize::MAX));
            let tail = ZipTail {
                start: total - data.len() as u64,
                data,
                pos: 0,
            };
            if zip::ZipArchive::new(tail.clone()).is_ok() {
                return Ok(Some(tail));
            }
        }

        // 416/501 (GitHub mislabels out-of-range as 501) or an unparsable
        // partial read: fall back to a full download.
        let full = self.fetch(http, url, headers, CacheTtl::Indefinite).await?;
        if !(200..300).contains(&full.status) {
            return Ok(None);
        }
        Ok(Some(ZipTail::complete(full.body)))
    }

    async fn find_match_from_zip_contents(
        &self,
        http: &HttpClient,
        assets: &[GhAsset],
        desired_flavour: Option<Flavour>,
    ) -> AnyOutcome<Option<GhAsset>> {
        let candidates: Vec<&GhAsset> = assets
            .iter()
            .filter(|a| {
                a.state == "uploaded"
                    && matches!(
                        a.content_type.as_str(),
                        "application/zip" | "application/x-zip-compressed"
                    )
                    && a.name.ends_with(".zip")
                    && !a.name.contains("-nolib")
            })
            .collect();
        if candidates.is_empty() {
            return Ok(None);
        }

        let download_headers = self.headers(HeadersIntent::Download);
        let download_headers: Vec<(&str, &str)> = download_headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let all_extensions = all_toc_extensions();
        let desired_extensions = match desired_flavour {
            Some(f) => normalised_toc_extensions(f),
            None => all_extensions.clone(),
        };

        for candidate in candidates {
            let Some(tail) = self
                .fetch_tail_or_full(http, &download_headers, &candidate.url)
                .await?
            else {
                continue;
            };
            let is_complete = tail.is_complete();

            let Ok(mut archive) = zip::ZipArchive::new(tail) else {
                continue;
            };
            let Ok(names) = archive
                .file_names()
                .map(|name| name.map(Cow::into_owned))
                .collect::<Result<Vec<String>, _>>()
            else {
                continue;
            };

            let toc_filenames: Vec<String> =
                crate::pkg_archives::find_archive_addon_tocs(names.iter().map(String::as_str))
                    .into_iter()
                    .filter(|(_, head)| candidate.name.contains(head.as_str()))
                    .map(|(name, _)| name)
                    .collect();
            if toc_filenames.is_empty() {
                continue;
            }

            if desired_flavour.is_none() {
                return Ok(Some(candidate.clone()));
            }

            let matches_by_filename = toc_filenames.iter().any(|n| {
                let lower = n.to_lowercase();
                desired_extensions
                    .iter()
                    .any(|ext| lower.ends_with(ext.as_str()))
            });
            if matches_by_filename {
                return Ok(Some(candidate.clone()));
            }

            let Some(main_toc) = toc_filenames
                .iter()
                .filter(|n| {
                    let lower = n.to_lowercase();
                    !all_extensions
                        .iter()
                        .any(|ext| lower.ends_with(ext.as_str()))
                })
                .min_by_key(|n| n.len())
                .cloned()
            else {
                continue;
            };

            let toc_bytes: Vec<u8> = if is_complete {
                let Ok(mut entry) = archive.by_name(&main_toc) else {
                    continue;
                };
                let mut buf = Vec::new();
                if std::io::Read::read_to_end(&mut entry, &mut buf).is_err() {
                    continue;
                }
                buf
            } else {
                // Need the file's actual content and don't have the whole
                // zip yet — fall back to a full download (see module docs).
                let Some((full_bytes, _)) = self
                    .fetch_tail_or_full_force_complete(http, &download_headers, &candidate.url)
                    .await?
                else {
                    continue;
                };
                let Ok(mut full_archive) = zip::ZipArchive::new(Cursor::new(full_bytes)) else {
                    continue;
                };
                let Ok(mut entry) = full_archive.by_name(&main_toc) else {
                    continue;
                };
                let mut buf = Vec::new();
                if std::io::Read::read_to_end(&mut entry, &mut buf).is_err() {
                    continue;
                }
                buf
            };

            let toc = crate::toc::parse_str(&String::from_utf8_lossy(&toc_bytes));
            let matches_by_interface = toc
                .interface
                .iter()
                .any(|i| desired_flavour == Flavour::from_build_number(*i));
            if matches_by_interface {
                return Ok(Some(candidate.clone()));
            }
        }

        Ok(None)
    }

    async fn fetch_tail_or_full_force_complete(
        &self,
        http: &HttpClient,
        headers: &[(&str, &str)],
        url: &str,
    ) -> AnyOutcome<Option<(Vec<u8>, bool)>> {
        let full = self.fetch(http, url, headers, CacheTtl::Indefinite).await?;
        if !(200..300).contains(&full.status) {
            return Ok(None);
        }
        Ok(Some((full.body, true)))
    }

    async fn find_match_from_release_json(
        &self,
        http: &HttpClient,
        assets: &[GhAsset],
        release_json_asset: &GhAsset,
        desired_flavour: Option<Flavour>,
    ) -> AnyOutcome<Option<GhAsset>> {
        let download_headers = self.headers(HeadersIntent::Download);
        let download_headers: Vec<(&str, &str)> = download_headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let response = self
            .fetch(
                http,
                &release_json_asset.url,
                &download_headers,
                CacheTtl::For(Duration::from_secs(86_400)),
            )
            .await?;
        if !(200..300).contains(&response.status) {
            return Err(InternalError::new(format!(
                "HTTP {} for {}",
                response.status, release_json_asset.url
            ))
            .into());
        }
        let packager: PackagerReleaseJson = serde_json::from_slice(&response.body)?;
        if packager.releases.is_empty() {
            return Ok(None);
        }

        let is_compatible = |release: &PackagerRelease| -> bool {
            match desired_flavour {
                Some(flavour) => {
                    let want = packager_flavor(flavour);
                    release.metadata.iter().any(|m| {
                        m.flavor == want && Flavour::from_build_number(m.interface) == Some(flavour)
                    })
                }
                None => true,
            }
        };

        let Some(matching_release) = packager
            .releases
            .iter()
            .find(|r| !r.nolib && is_compatible(r))
        else {
            return Ok(None);
        };

        Ok(assets
            .iter()
            .find(|a| a.name == matching_release.filename && a.state == "uploaded")
            .cloned())
    }

    async fn find_match(
        &self,
        http: &HttpClient,
        release: &GhRelease,
        desired_flavours: &[Option<Flavour>],
    ) -> AnyOutcome<Option<GhAsset>> {
        let release_json_asset = release
            .assets
            .iter()
            .find(|a| a.name == "release.json" && a.state == "uploaded");

        for &desired in desired_flavours {
            let matched = match release_json_asset {
                Some(rj) => {
                    self.find_match_from_release_json(http, &release.assets, rj, desired)
                        .await?
                }
                None => {
                    self.find_match_from_zip_contents(http, &release.assets, desired)
                        .await?
                }
            };
            if matched.is_some() {
                return Ok(matched);
            }
        }
        Ok(None)
    }
}

#[async_trait::async_trait]
impl Resolver for GitHubResolver {
    fn metadata(&self) -> SourceMetadata {
        SourceMetadata {
            id: "github",
            name: "GitHub",
            strategies: &[
                Strategy::AnyFlavour,
                Strategy::AnyReleaseType,
                Strategy::VersionEq,
            ],
            changelog_format: ChangelogFormat::Markdown,
            addon_toc_key: None,
        }
    }

    fn get_alias_from_url(&self, url: &str) -> Option<String> {
        let parsed = Url::parse(url).ok()?;
        if parsed.host_str() != Some("github.com") {
            return None;
        }
        let segments: Vec<&str> = parsed.path_segments()?.collect();
        if segments.len() >= 2 {
            Some(format!("{}/{}", segments[0], segments[1]))
        } else {
            None
        }
    }

    /// Only [`GitHubHandler::Gh`] has a pre-flight check: `gh` itself needs
    /// to be on `PATH`. [`GitHubHandler::Token`] is never disabled here —
    /// same as before this handler existed, a missing/invalid token just
    /// means anonymous (lower-rate-limited) requests, not a hard failure.
    /// A missing/expired `gh auth login` similarly surfaces as a normal
    /// `gh api` failure on the actual request, not here.
    fn get_disabled_reason(&self) -> Option<String> {
        if self.handler != GitHubHandler::Gh {
            return None;
        }
        #[cfg(test)]
        return None;
        #[cfg(not(test))]
        {
            match std::process::Command::new("gh").arg("--version").output() {
                Ok(output) if output.status.success() => None,
                _ => Some(
                    "gh CLI not found on PATH — install it (https://cli.github.com) and run \
                     `gh auth login`"
                        .to_owned(),
                ),
            }
        }
    }

    fn make_request_headers(&self, intent: HeadersIntent) -> Vec<(String, String)> {
        let mut headers = vec![("X-GitHub-Api-Version".to_owned(), "2022-11-28".to_owned())];
        let accept = if intent == HeadersIntent::Download {
            "application/octet-stream"
        } else {
            "application/vnd.github+json"
        };
        headers.push(("Accept".to_owned(), accept.to_owned()));
        // `gh` carries its own auth; a client-side Authorization header is
        // only meaningful (and only ever added) for the direct-HTTP path.
        if self.handler == GitHubHandler::Token
            && let Some(token) = &self.token
        {
            headers.push((
                "Authorization".to_owned(),
                format!("token {}", token.expose()),
            ));
        }
        headers
    }

    async fn resolve_one_impl(
        &self,
        http: &HttpClient,
        flavour: Flavour,
        defn: &Defn,
    ) -> AnyOutcome<PkgCandidate> {
        let headers = self.headers(HeadersIntent::Fetch);
        let headers: Vec<(&str, &str)> = headers
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let id_or_alias = defn.id.clone().unwrap_or_else(|| defn.alias.clone());
        let (repo_ident, tag_prefix) = split_tag_prefix(&id_or_alias);
        let repo_url = if is_numeric(repo_ident) {
            format!("{}/repositories/{repo_ident}", self.api_base())
        } else {
            format!(
                "{}/repos/{}",
                self.api_base(),
                split_tag_prefix(&defn.alias).0
            )
        };

        let project_response = self
            .fetch(
                http,
                &repo_url,
                &headers,
                CacheTtl::For(Duration::from_secs(3600)),
            )
            .await?;
        if project_response.status == 404 {
            return Err(ManagerError::PkgNonexistent.into());
        }
        if !(200..300).contains(&project_response.status) {
            return Err(InternalError::new(format!(
                "HTTP {} for {repo_url}",
                project_response.status
            ))
            .into());
        }
        let project: GhRepo = serde_json::from_slice(&project_response.body)?;

        let version_eq = defn.strategies.version_eq.as_deref();
        let mut releases = match tag_prefix {
            None => {
                let release_url = match version_eq {
                    Some(v) => format!("{repo_url}/releases/tags/{v}"),
                    None => format!("{repo_url}/releases?per_page=10"),
                };
                self.fetch_releases(http, &headers, &release_url).await?
            }
            Some(prefix) => {
                self.fetch_prefixed_releases(http, &headers, &repo_url, prefix, defn)
                    .await?
            }
        };

        // Only users with push access get draft releases, but filter just in case.
        releases.retain(|r| !r.draft);

        // Allow pre-releases only if no stable releases exist or explicitly opted into.
        if !defn.strategies.any_release_type && releases.iter().any(|r| !r.prerelease) {
            releases.retain(|r| !r.prerelease);
        }

        if releases.is_empty() {
            return Err(ManagerError::PkgFilesNotMatching {
                strategies: defn.strategies.clone(),
            }
            .into());
        }

        let mut desired_flavours = vec![Some(flavour)];
        if defn.strategies.any_flavour {
            desired_flavours.push(None);
        }

        let mut found: Option<(GhRelease, GhAsset)> = None;
        for release in &releases {
            if let Some(asset) = self.find_match(http, release, &desired_flavours).await? {
                found = Some((release.clone(), asset));
                break;
            }
        }

        let Some((release, asset)) = found else {
            return Err(ManagerError::PkgFilesNotMatching {
                strategies: defn.strategies.clone(),
            }
            .into());
        };

        let date_published = parse_iso_datetime(&release.published_at)?;

        // A tag prefix is part of the package's identity, so several release
        // streams of one monorepo get distinct lock entries (keyed by
        // `(source, id)`) and `Pkg::to_defn` round-trips the prefix back here.
        let (id, slug, name) = match tag_prefix {
            None => (
                project.id.to_string(),
                project.full_name.to_lowercase(),
                project.name,
            ),
            Some(prefix) => (
                format!("{}{TAG_PREFIX_SEP}{prefix}", project.id),
                format!(
                    "{}{TAG_PREFIX_SEP}{prefix}",
                    project.full_name.to_lowercase()
                ),
                format!(
                    "{} ({})",
                    project.name,
                    prefix.trim_end_matches(['/', '-', '_', '@'])
                ),
            ),
        };

        Ok(PkgCandidate {
            id,
            slug,
            name,
            description: project.description.unwrap_or_default(),
            url: project.html_url,
            download_url: asset.url,
            date_published,
            version: release.tag_name,
            changelog_url: format!("data:,{}", super::percent_encode(&release.body)),
            deps: Vec::new(),
        })
    }
}
