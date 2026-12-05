//! UniFFI façade for the shared release-version comparison
//! ([`fauna_core::version::is_newer`]).
//!
//! The canonical "is a newer release available?" semver check. The Rust-native
//! Linux app calls `fauna_core::version::is_newer` directly; this export gives
//! Apple / Windows / Android the identical, spec-correct compare so no client
//! re-derives semver per platform (priority #2/#1 — the update-checker analog of
//! `handle::validate_handle`). Replaces the hand-rolled tuple parsers that
//! mishandled pre-release tags and build metadata (e.g. the windows
//! `UpdateService.IsNewer`, whose lenient int-tuple treated `1.0.0-beta` as equal
//! to `1.0.0`). See `libs/fauna-core/src/version.rs`.
//!
//! Also the FFI face of the update notice's asked check
//! (`installers/README.md` § Knowing a newer version is out):
//! [`check_for_newer_release`], over `fauna_client::update_look`, plus
//! [`release_feed_origin`] — so windows and macOS keep neither a feed URL nor a
//! round trip of their own. The once-per-sign-in look is not here: it reads the
//! signed-in nest through `FfiNestClient::look_for_newer_release_at_sign_in`.
//! The records crossing the boundary are this module's own ([`NewerRelease`],
//! [`NewerReleaseCheck`]).

/// UniFFI face of [`fauna_core::version::is_newer`]. Returns `true` when
/// `candidate` is a strictly newer release than `current`. Both are semver
/// strings without a leading `v` (callers strip it); a parse failure on either
/// side returns `false` — never prompt an update on an unparseable version.
#[uniffi::export]
pub fn is_newer(current: String, candidate: String) -> bool {
    fauna_core::version::is_newer(&current, &candidate)
}

/// This crate's own build version — the workspace version every workspace
/// member shares via `version.workspace = true`, `fauna-sync-agent` (the
/// local sync-agent binary) included. A Rust-native app compares its own
/// `env!("CARGO_PKG_VERSION")` against `GetServiceStatus.version` to derive
/// [`AgentHealthState`](https://docs.rs/fauna-client-sync) (`sync-agent.md`
/// § Local agent health); a non-Rust client (Windows) has no such constant of
/// its own — its C# assembly version is MSBuild-derived and does NOT track the
/// Cargo workspace version — so it needs this export to make the identical
/// comparison instead of drifting onto its own (unrelated) version string.
#[uniffi::export]
pub fn fauna_ffi_build_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// The organisation's terms URL ([`fauna_core::TERMS_URL`]) — the target of
/// Settings' `settings-terms-link` and the onboarding notice's
/// `onboarding-terms-link` on the apps that open it in the browser, so no app
/// spells the URL (`terms-and-content-guidelines.md` § The decisions, item 4 (d)).
#[uniffi::export]
pub fn fauna_ffi_terms_url() -> String {
    fauna_core::TERMS_URL.to_string()
}

/// The release feed's production origin
/// ([`fauna_core::version::GITHUB_API_ORIGIN`]) — what [`check_for_newer_release`]
/// is called with outside e2e automation, so no app spells a feed URL of its
/// own. Under e2e, each app's compile-gated
/// `FAUNA_E2E_RELEASE_FEED_URL` seam passes the harness's stub feed instead.
#[uniffi::export]
pub fn release_feed_origin() -> String {
    fauna_core::version::GITHUB_API_ORIGIN.to_owned()
}

/// A newer release, as the update notice paints it: "version `version` is out,
/// get it at `release_page_url`".
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewerRelease {
    /// The tag as the feed spells it (`v0.2.0`).
    pub tag: String,
    /// The bare version (`0.2.0`) — the tag without its leading `v`.
    pub version: String,
    /// The release page every channel's artifacts hang off
    /// ([`fauna_core::version::release_page_url`]).
    pub release_page_url: String,
}

impl NewerRelease {
    pub(crate) fn from_tag(tag: String) -> Self {
        Self {
            version: tag.trim_start_matches('v').to_owned(),
            release_page_url: fauna_core::version::release_page_url(&tag),
            tag,
        }
    }
}

/// UniFFI face of [`fauna_client::update_look::NewerReleaseCheck`]: what the
/// asked check found.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum NewerReleaseCheck {
    /// A newer release is out.
    Newer { release: NewerRelease },
    /// The feed answered and nothing newer is out.
    UpToDate,
    /// No answer, or one that is not even JSON: tell the user the check failed.
    Failed,
}

impl From<fauna_client::update_look::NewerReleaseCheck> for NewerReleaseCheck {
    fn from(check: fauna_client::update_look::NewerReleaseCheck) -> Self {
        use fauna_client::update_look::NewerReleaseCheck as Shared;
        match check {
            Shared::Newer { tag } => Self::Newer {
                release: NewerRelease::from_tag(tag),
            },
            Shared::UpToDate => Self::UpToDate,
            Shared::Failed => Self::Failed,
        }
    }
}

/// The desktop app this library is linked into, named by the file a release
/// carries for it — the one the update notice may offer
/// (`installers/README.md` § Knowing a newer version is out → *Only a release
/// that holds this app's file*). Only the windows and macOS desktop apps call
/// the update functions through this library; the phone apps have no notice,
/// and a build for any other target (the host's own unit tests) answers as
/// the macOS app.
pub(crate) const THIS_APP: fauna_core::version::AppFile = if cfg!(target_os = "windows") {
    fauna_core::version::AppFile::WindowsDesktop
} else {
    fauna_core::version::AppFile::MacosDesktop
};

/// The asked check — the "Check for Updates" door's one round trip — over
/// [`fauna_client::update_look::check_for_newer_release_over_http`], against
/// this build's own version. `feed_origin` is [`release_feed_origin`] in
/// production; `user_agent` names the calling app (`fauna-windows/0.1.2`).
///
/// Runs on the crate's tokio runtime (`fauna_uniffi_async::export`): the
/// reqwest round trip panics without a reactor.
#[fauna_uniffi_async::export]
pub async fn check_for_newer_release(feed_origin: String, user_agent: String) -> NewerReleaseCheck {
    fauna_client::update_look::check_for_newer_release_over_http(
        &reqwest::Client::new(),
        &feed_origin,
        &user_agent,
        env!("CARGO_PKG_VERSION"),
        THIS_APP,
    )
    .await
    .into()
}

#[cfg(test)]
mod tests {
    use super::{
        NewerRelease, NewerReleaseCheck, check_for_newer_release, fauna_ffi_build_version,
        fauna_ffi_terms_url, is_newer, release_feed_origin,
    };

    #[test]
    fn the_feed_origin_is_the_shared_production_one() {
        assert_eq!(
            release_feed_origin(),
            fauna_core::version::GITHUB_API_ORIGIN
        );
    }

    #[test]
    fn a_newer_release_carries_its_bare_version_and_release_page() {
        assert_eq!(
            NewerRelease::from_tag("v9.9.9".into()),
            NewerRelease {
                tag: "v9.9.9".into(),
                version: "9.9.9".into(),
                release_page_url: fauna_core::version::release_page_url("v9.9.9"),
            }
        );
    }

    /// Serve one HTTP answer from a loopback listener; return its origin.
    async fn serve_once(body: String) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let _ = sock.read(&mut buf).await.unwrap();
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(reply.as_bytes()).await.unwrap();
        });
        origin
    }

    /// An origin nothing listens on: bound, then dropped.
    async fn closed_origin() -> String {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}", l.local_addr().unwrap())
    }

    /// A release list of one release, `version`, holding `files`.
    fn list(version: &str, files: &[String]) -> String {
        let assets: Vec<_> = files
            .iter()
            .map(|f| serde_json::json!({ "name": f }))
            .collect();
        serde_json::json!([{ "tag_name": format!("v{version}"), "assets": assets }]).to_string()
    }

    /// This app's file in the release `version`.
    fn this_apps_file(version: &str) -> String {
        super::THIS_APP.file_names()[0].replace("{version}", version)
    }

    #[tokio::test]
    async fn the_asked_check_tells_newer_up_to_date_and_failed_apart() {
        let newer = serve_once(list("9.9.9", &[this_apps_file("9.9.9")])).await;
        assert_eq!(
            check_for_newer_release(newer, "fauna-test/0".into()).await,
            NewerReleaseCheck::Newer {
                release: NewerRelease::from_tag("v9.9.9".into())
            }
        );
        let running = env!("CARGO_PKG_VERSION");
        let same = serve_once(list(running, &[this_apps_file(running)])).await;
        assert_eq!(
            check_for_newer_release(same, "fauna-test/0".into()).await,
            NewerReleaseCheck::UpToDate
        );
        // A newer release holding no file for this app is no update.
        let nest_only = serve_once(list("9.9.9", &["fauna-nest-x86_64-linux".into()])).await;
        assert_eq!(
            check_for_newer_release(nest_only, "fauna-test/0".into()).await,
            NewerReleaseCheck::UpToDate
        );
        assert_eq!(
            check_for_newer_release(closed_origin().await, "fauna-test/0".into()).await,
            NewerReleaseCheck::Failed
        );
    }

    /// This crate's build version must match the workspace version verbatim
    /// (`Cargo.toml`'s `[workspace.package].version`) — it's what makes the
    /// windows Running/RestartPending comparison against `fauna-sync-agent`'s
    /// own `env!("CARGO_PKG_VERSION")` correct, since both crates inherit it
    /// via `version.workspace = true`.
    #[test]
    fn build_version_matches_the_workspace_version() {
        assert_eq!(fauna_ffi_build_version(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn terms_url_is_the_shared_constant() {
        assert_eq!(fauna_ffi_terms_url(), fauna_core::TERMS_URL);
    }

    #[test]
    fn forwards_to_shared_spec_correct_compare() {
        // Ordinary newer cases (a lenient tuple parser gets these right too).
        assert!(is_newer("1.2.3".into(), "1.2.4".into()));
        // Numeric (not lexical) component compare.
        assert!(is_newer("1.9.0".into(), "1.10.0".into()));
        // Pre-release ordering — the gap in the hand-rolled per-app parsers:
        // a pre-release is OLDER than its release.
        assert!(is_newer("1.0.0-beta".into(), "1.0.0".into()));
        assert!(!is_newer("1.0.0".into(), "1.0.0-beta".into()));
        // Build metadata is ignored by precedence.
        assert!(!is_newer("1.2.3".into(), "1.2.3+build.9".into()));
        // Unparseable (forgotten `v` strip / garbage) -> not newer.
        assert!(!is_newer("1.2.3".into(), "v1.2.4".into()));
        assert!(!is_newer("1.2.3".into(), "not-a-version".into()));
    }
}
