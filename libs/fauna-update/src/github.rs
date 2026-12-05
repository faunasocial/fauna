//! GitHub Releases API client for version discovery.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use semver::Version;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    published_at: Option<String>,
    /// Absent from a stub feed's answer: an empty list makes
    /// [`resolve_release_info`] answer "no artifact matching", exactly as a
    /// list without this platform's does.
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// Information about an available release.
#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub version: Version,
    pub release_url: String,
    pub published_at: Option<String>,
    pub artifact_url: String,
    pub signature_url: String,
    pub sums_url: Option<String>,
}

/// The newest published release, as the release host names it — its version
/// whatever platforms it carries artifacts for — and, per app, the newest
/// release holding that app's file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestRelease {
    pub version: Version,
    pub release_url: String,
    /// The newest release holding each app's file, keyed by
    /// `fauna_core::version::AppFile::key` (versions without the `v`): what
    /// the nest reports so that an app is offered only a release it can
    /// install (`installers/README.md` § Knowing a newer version is out →
    /// *Only a release that holds this app's file*).
    pub newest_for: BTreeMap<String, String>,
}

/// The newest published release of [`fauna_core::version::RELEASE_REPO`], as
/// the release list at `origin` names it — counted whatever its asset names
/// (resolving this platform's artifact is [`check_latest`]'s, for the apply
/// step) — with each app's newest release holding its file. `None` when the
/// repository has published none.
///
/// The list, not `releases/latest`: the newest release may hold no app's
/// file (a patch release of the nest alone), and the one release
/// `releases/latest` answers would hide the earlier one that does.
pub async fn latest_release(
    client: &reqwest::Client,
    origin: &str,
) -> Result<Option<LatestRelease>> {
    let url = fauna_core::version::releases_api_url(origin);
    let resp = client
        .get(&url)
        .header("User-Agent", "fauna-update")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("GitHub API request failed")?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        tracing::debug!("no releases found at {url}");
        return Ok(None);
    }
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        bail!("GitHub API returned {status}: {body}");
    }
    let body = resp.text().await.context("reading the release list")?;
    latest_from_list(&body)
}

/// The pure half of [`latest_release`]: the release list's newest release
/// and each app's.
fn latest_from_list(body: &str) -> Result<Option<LatestRelease>> {
    let releases = fauna_core::version::releases_from_list_json(body)
        .context("the release list is not a list of releases")?;
    let Some(newest) = fauna_core::version::newest_release(&releases) else {
        return Ok(None);
    };
    Ok(Some(LatestRelease {
        version: tag_version(&newest.tag)?,
        release_url: fauna_core::version::release_page_url(&newest.tag),
        newest_for: fauna_core::version::newest_release_per_app(&releases),
    }))
}

/// Check GitHub Releases for a version newer than `current`, resolving this
/// platform's artifact, signature and sums — what the apply step downloads.
///
/// Returns `None` if the current version is up to date or newer.
pub async fn check_latest(
    client: &reqwest::Client,
    origin: &str,
    current: &Version,
    artifact_prefix: &str,
    target: &str,
) -> Result<Option<ReleaseInfo>> {
    match fetch_latest(client, origin).await? {
        Some(release) => resolve_release_info(release, current, artifact_prefix, target),
        None => Ok(None),
    }
}

/// The release API at `origin`'s "newest release" answer, read at
/// [`fauna_core::version::latest_release_api_url`] — the one URL every checker
/// requests — or `None` when the repository has published none. Anonymous, always: the request carries a
/// fixed `User-Agent` and no credential — the `github_token` that once rode
/// here as a `Bearer` header was a `nest.toml` knob no user or admin would
/// choose, so it was REMOVED 2026-10-19 under `principles.md` § One
/// configuration surface (a constant's stand-in); the anonymous rate limit is
/// ample for one check a day, and the loop's back-off covers the rest.
async fn fetch_latest(client: &reqwest::Client, origin: &str) -> Result<Option<Release>> {
    let url = fauna_core::version::latest_release_api_url(origin);

    let req = client
        .get(&url)
        .header("User-Agent", "fauna-update")
        .header("Accept", "application/vnd.github+json");

    let resp = req.send().await.context("GitHub API request failed")?;

    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        tracing::debug!("no releases found at {url}");
        return Ok(None);
    }

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        bail!("GitHub API returned {status}: {body}");
    }

    Ok(Some(resp.json().await.context("parsing release JSON")?))
}

/// The version a release tag names (`v1.2.3` or `1.2.3`).
fn tag_version(tag_name: &str) -> Result<Version> {
    let tag = tag_name.strip_prefix('v').unwrap_or(tag_name);
    Version::parse(tag).with_context(|| format!("invalid semver in tag: {tag_name}"))
}

/// Decide whether `release` is an upgrade over `current`, and if so resolve
/// which of its assets are this platform's artifact/signature/sums. Pulled
/// out of [`check_latest`] as the pure (network-free) half of that function.
fn resolve_release_info(
    release: Release,
    current: &Version,
    artifact_prefix: &str,
    target: &str,
) -> Result<Option<ReleaseInfo>> {
    let remote_version = tag_version(&release.tag_name)?;

    // Downgrade protection: only update if strictly newer
    if remote_version <= *current {
        return Ok(None);
    }

    // Find the matching artifact for this platform
    let artifact_name = format!("{artifact_prefix}-v{remote_version}-{target}");
    let artifact = release
        .assets
        .iter()
        .find(|a| a.name == artifact_name || a.name == format!("{artifact_name}.exe"))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no artifact matching '{artifact_name}' in release {}",
                release.tag_name
            )
        })?;

    let sig_name = format!("{}.sig", artifact.name);
    let signature = release
        .assets
        .iter()
        .find(|a| a.name == sig_name)
        .ok_or_else(|| anyhow::anyhow!("no signature file '{sig_name}' in release"))?;

    let sums = release
        .assets
        .iter()
        .find(|a| a.name == "SHA256SUMS")
        .map(|a| a.browser_download_url.clone());

    Ok(Some(ReleaseInfo {
        version: remote_version,
        release_url: release.html_url,
        published_at: release.published_at,
        artifact_url: artifact.browser_download_url.clone(),
        signature_url: signature.browser_download_url.clone(),
        sums_url: sums,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison_blocks_downgrade() {
        let current = Version::parse("1.0.0").unwrap();
        let older = Version::parse("0.9.0").unwrap();
        assert!(older <= current);
    }

    #[test]
    fn version_comparison_allows_upgrade() {
        let current = Version::parse("1.0.0").unwrap();
        let newer = Version::parse("1.1.0").unwrap();
        assert!(newer > current);
    }

    fn asset(name: &str) -> Asset {
        Asset {
            name: name.to_string(),
            browser_download_url: format!("https://example.com/{name}"),
        }
    }

    fn release(tag_name: &str, assets: Vec<Asset>) -> Release {
        Release {
            tag_name: tag_name.to_string(),
            html_url: "https://example.com/releases/latest".to_string(),
            published_at: Some("2026-07-18T00:00:00Z".to_string()),
            assets,
        }
    }

    const PREFIX: &str = "fauna-desktop";
    const TARGET: &str = "x86_64-unknown-linux-gnu";

    fn full_asset_set(version: &str) -> Vec<Asset> {
        let artifact_name = format!("{PREFIX}-v{version}-{TARGET}");
        vec![
            asset(&artifact_name),
            asset(&format!("{artifact_name}.sig")),
            asset("SHA256SUMS"),
        ]
    }

    #[test]
    fn resolve_release_info_blocks_a_downgrade() {
        let current = Version::parse("2.0.0").unwrap();
        let r = release("v1.9.0", full_asset_set("1.9.0"));
        let result = resolve_release_info(r, &current, PREFIX, TARGET).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn resolve_release_info_blocks_the_same_version() {
        let current = Version::parse("1.0.0").unwrap();
        let r = release("v1.0.0", full_asset_set("1.0.0"));
        let result = resolve_release_info(r, &current, PREFIX, TARGET).unwrap();
        assert!(result.is_none(), "equal version must not be an upgrade");
    }

    #[test]
    fn resolve_release_info_strips_the_v_prefix() {
        let current = Version::parse("1.0.0").unwrap();
        let r = release("v1.2.3", full_asset_set("1.2.3"));
        let info = resolve_release_info(r, &current, PREFIX, TARGET)
            .unwrap()
            .unwrap();
        assert_eq!(info.version, Version::parse("1.2.3").unwrap());
    }

    #[test]
    fn resolve_release_info_accepts_a_tag_without_v_prefix() {
        let current = Version::parse("1.0.0").unwrap();
        let r = release("1.2.3", full_asset_set("1.2.3"));
        let info = resolve_release_info(r, &current, PREFIX, TARGET)
            .unwrap()
            .unwrap();
        assert_eq!(info.version, Version::parse("1.2.3").unwrap());
    }

    #[test]
    fn resolve_release_info_errors_on_invalid_semver_tag() {
        let current = Version::parse("1.0.0").unwrap();
        let r = release("not-a-version", vec![]);
        let err = resolve_release_info(r, &current, PREFIX, TARGET).unwrap_err();
        assert!(err.to_string().contains("invalid semver"));
    }

    #[test]
    fn the_newest_release_is_known_whatever_its_files_and_each_app_gets_its_own() {
        // A release is known whatever its asset names: the published set names
        // binaries `<package>-<arch>-<os>`, not the apply step's
        // `<prefix>-v<version>-<target>`. A nest-only patch release is the
        // newest; each app's newest is the release that holds its file.
        let body = serde_json::json!([
            {"tag_name": "v1.2.4", "assets": [{"name": "fauna-nest-x86_64-linux"}]},
            {"tag_name": "v1.2.3", "assets": [{"name": "fauna-tui-x86_64-linux.tar.gz"}]},
        ])
        .to_string();
        let latest = latest_from_list(&body).unwrap().unwrap();
        assert_eq!(latest.version, Version::parse("1.2.4").unwrap());
        assert_eq!(
            latest.release_url,
            fauna_core::version::release_page_url("v1.2.4")
        );
        assert_eq!(
            latest.newest_for,
            BTreeMap::from([("tui-linux".to_owned(), "1.2.3".to_owned())])
        );
        // No release published: nothing known. Not a list: an error.
        assert_eq!(latest_from_list("[]").unwrap(), None);
        assert!(latest_from_list(r#"{"message":"rate limit"}"#).is_err());
    }

    #[test]
    fn resolve_release_info_finds_the_matching_artifact() {
        let current = Version::parse("1.0.0").unwrap();
        let r = release("v1.2.3", full_asset_set("1.2.3"));
        let info = resolve_release_info(r, &current, PREFIX, TARGET)
            .unwrap()
            .unwrap();
        assert_eq!(
            info.artifact_url,
            format!("https://example.com/{PREFIX}-v1.2.3-{TARGET}")
        );
        assert_eq!(
            info.signature_url,
            format!("https://example.com/{PREFIX}-v1.2.3-{TARGET}.sig")
        );
        assert_eq!(
            info.sums_url.as_deref(),
            Some("https://example.com/SHA256SUMS")
        );
        assert_eq!(info.release_url, "https://example.com/releases/latest");
        assert_eq!(info.published_at.as_deref(), Some("2026-07-18T00:00:00Z"));
    }

    #[test]
    fn resolve_release_info_falls_back_to_the_exe_suffixed_artifact_name() {
        let current = Version::parse("1.0.0").unwrap();
        let artifact_name = format!("{PREFIX}-v1.2.3-{TARGET}");
        let r = release(
            "v1.2.3",
            vec![
                asset(&format!("{artifact_name}.exe")),
                asset(&format!("{artifact_name}.exe.sig")),
            ],
        );
        let info = resolve_release_info(r, &current, PREFIX, TARGET)
            .unwrap()
            .unwrap();
        assert_eq!(
            info.artifact_url,
            format!("https://example.com/{artifact_name}.exe")
        );
        assert_eq!(info.sums_url, None, "no SHA256SUMS asset was provided");
    }

    #[test]
    fn resolve_release_info_errors_when_no_matching_artifact() {
        let current = Version::parse("1.0.0").unwrap();
        let r = release("v1.2.3", vec![asset("some-other-binary")]);
        let err = resolve_release_info(r, &current, PREFIX, TARGET).unwrap_err();
        assert!(err.to_string().contains("no artifact matching"));
    }

    #[test]
    fn resolve_release_info_errors_when_signature_asset_is_missing() {
        let current = Version::parse("1.0.0").unwrap();
        let artifact_name = format!("{PREFIX}-v1.2.3-{TARGET}");
        let r = release("v1.2.3", vec![asset(&artifact_name)]);
        let err = resolve_release_info(r, &current, PREFIX, TARGET).unwrap_err();
        assert!(err.to_string().contains("no signature file"));
    }

    /// The check reads the origin it is handed, at the one release-list path
    /// every checker requests, and folds a release with no `assets` —
    /// `installers/README.md` § Knowing a newer version is out → *Where a
    /// test nest's check reads*.
    #[tokio::test]
    async fn latest_release_reads_the_handed_origin_without_an_asset_list() {
        use wiremock::matchers::{header, method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let latest_path = format!("/repos/{}/releases", fauna_core::version::RELEASE_REPO);
        Mock::given(method("GET"))
            .and(path(latest_path.as_str()))
            .and(header("User-Agent", "fauna-update"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!([{
                    "tag_name": "v99.0.0",
                    "html_url": "https://example.com/releases/tag/v99.0.0",
                }])),
            )
            .expect(1)
            .mount(&server)
            .await;

        let latest = latest_release(&reqwest::Client::new(), &server.uri())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(latest.version, Version::parse("99.0.0").unwrap());
        assert!(
            latest.newest_for.is_empty(),
            "no release holds an app's file"
        );

        let requests = server.received_requests().await.unwrap();
        assert_eq!(requests.len(), 1);
        // wiremock re-spells the host it reports, so the path is what is
        // compared: the origin's own `releases_api_url` path.
        let wanted = fauna_core::version::releases_api_url(&server.uri());
        assert!(wanted.ends_with(requests[0].url.path()));
        assert_eq!(requests[0].url.path(), latest_path);
    }

    #[test]
    fn a_release_without_an_asset_list_resolves_no_artifact() {
        let r: Release = serde_json::from_value(serde_json::json!({
            "tag_name": "v1.2.3",
            "html_url": "https://example.com/releases/tag/v1.2.3",
        }))
        .unwrap();
        let current = Version::parse("1.0.0").unwrap();
        let err = resolve_release_info(r, &current, PREFIX, TARGET).unwrap_err();
        assert!(err.to_string().contains("no artifact matching"));
    }
}
