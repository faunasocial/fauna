//! The release feed's round trip, and the once-per-sign-in look built on it.
//!
//! **The rule** (`installers/README.md` § Knowing a newer version is out, as
//! amended 2026-10-03): an app that checks for a newer version does two things
//! and no more — it answers when the user asks, and once per sign-in it looks
//! by itself and shows the same notice. Never a timer, never a download, never
//! a self-replacement. This module is the shared half of both: the HTTP round
//! trip to the release feed ([`fetch_releases`]), the asked check
//! ([`check_for_newer_release`]) and the sign-in look ([`look_at_sign_in`]),
//! so no app keeps its own copy of any. Rust apps call them directly; windows
//! and macOS reach the same functions through `fauna-ffi`'s `version` module.
//! What the feed looks like, which files are an app's and what counts as
//! *newer* stay in `fauna_core::version`.
//!
//! **Only a release that holds this app's file is offered** (`installers/README.md`
//! § Knowing a newer version is out → *Only a release that holds this app's
//! file*). Every function here takes the calling app's
//! [`AppFile`](fauna_core::version::AppFile): the asked check reads the release
//! list and offers the newest release holding that file, and the sign-in look
//! reads the nest's per-app field — so a patch release of the nest alone is
//! offered to no app.
//!
//! **A failed look is silent.** The asked check reports its own failure where
//! the user pressed the button; the unasked look has nobody waiting on it, so
//! every failure — offline, a rate-limited feed, a body that is not the feed's
//! shape — folds to "nothing to say" (`None`), never an error surface.
//!
//! **Where the look reads from.** The nest the app has just signed in to —
//! its `fauna.nest.info` reply's `newest_release` — so the unasked look
//! contacts no third party; a nest that says nothing means no notice, never a
//! fall-back to the release host (`installers/README.md` § Knowing a newer
//! version is out → *The nest's newest-release field*). The asked check
//! always reads the release host.

use std::future::Future;

use fauna_core::version::AppFile;
use fauna_protocol::RpcRequester;
#[cfg(test)]
use fauna_protocol::discovery::NestInfoReply;

/// Read the release feed's list of published releases off `origin`
/// (production: `fauna_core::version::GITHUB_API_ORIGIN`; under e2e
/// automation, the harness's stub feed) and return its body.
///
/// `user_agent` names the calling app (`fauna-tui/0.1.2`) — the feed's host
/// refuses requests without one. Any HTTP status comes back as a body: a
/// rate-limit or not-found answer is not the feed's shape, and
/// `fauna_core::version::newer_release_for_app_from_list_json` folds it to
/// "no update", so callers never special-case the status.
pub async fn fetch_releases(
    http: &reqwest::Client,
    origin: &str,
    user_agent: &str,
) -> Result<String, reqwest::Error> {
    http.get(fauna_core::version::releases_api_url(origin))
        .header("User-Agent", user_agent)
        .send()
        .await?
        .text()
        .await
}

/// What the asked check found — the three answers the user who pressed the
/// button is told apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewerReleaseCheck {
    /// A newer release is out: its tag as the feed spells it (`v0.2.0`).
    Newer { tag: String },
    /// The feed answered and nothing newer is out.
    UpToDate,
    /// No answer, or one that is not even JSON: the check failed, and the user
    /// reads it that way rather than as "up to date".
    Failed,
}

/// The asked check: one round trip to the feed, folded into the answer the
/// door paints — the newest release holding `app`'s file, when it is newer
/// than `current`. Unlike [`look_at_sign_in`], a failure is reported — the
/// user is waiting on it. `fetch` produces the feed body — in production
/// [`fetch_releases`] (see [`check_for_newer_release_over_http`]).
pub async fn check_for_newer_release<F, Fut, E>(
    current: &str,
    app: AppFile,
    fetch: F,
) -> NewerReleaseCheck
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<String, E>>,
    E: std::fmt::Display,
{
    let body = match fetch().await {
        Ok(body) => body,
        Err(e) => {
            tracing::warn!("[update_look] release feed unreachable: {e}");
            return NewerReleaseCheck::Failed;
        }
    };
    match fauna_core::version::newer_release_for_app_from_list_json(current, app, &body) {
        Some(tag) => NewerReleaseCheck::Newer { tag },
        // Not newer, no release holding this app's file, or not the feed's
        // shape: the shared parse folds all three to "no update" — but a body
        // that is not even JSON is a failed check, not an up-to-date one.
        None if serde_json::from_str::<serde_json::Value>(&body).is_ok() => {
            NewerReleaseCheck::UpToDate
        }
        None => NewerReleaseCheck::Failed,
    }
}

/// [`check_for_newer_release`] over the real feed: the form every app's
/// "Check for Updates" door calls.
pub async fn check_for_newer_release_over_http(
    http: &reqwest::Client,
    origin: &str,
    user_agent: &str,
    current: &str,
    app: AppFile,
) -> NewerReleaseCheck {
    check_for_newer_release(current, app, || fetch_releases(http, origin, user_agent)).await
}

/// The once-per-sign-in look: whether the nest the app has just signed in to
/// knows of a release newer than `current` that holds `app`'s file, as that
/// release's tag (`v0.2.0`,
/// the spelling the notice and [`fauna_core::version::release_page_url`]
/// take) — or `None` when it does not, when it says nothing (an older nest,
/// its update check off), or when the read failed (silent by rule).
///
/// Each app calls this once from its post-sign-in hook, with that sign-in's
/// nest, and paints the same notice its asked check paints. One read of
/// `fauna.nest.info` and nothing else: no request reaches the release host —
/// and that read is the connection's shared one
/// ([`fauna_protocol::read_nest_info`]), so a settings landing loaded on the
/// same connection draws no second.
pub async fn look_at_sign_in<R: RpcRequester>(
    nest: &R,
    current: &str,
    app: AppFile,
) -> Option<String> {
    match fauna_protocol::read_nest_info(nest).await {
        Ok(reply) => newer_release_from_nest(
            current,
            app,
            reply.newest_release.as_deref(),
            reply.newest_release_for.as_ref(),
        ),
        Err(e) => {
            tracing::debug!("[update_look] sign-in look failed silently: {e}");
            None
        }
    }
}

/// The pure half of [`look_at_sign_in`]: the tag to paint for the newest
/// release holding `app`'s file a nest reported, when it is newer than
/// `current`.
///
/// A nest that reports the per-app field (`newest_release_for`) is read by
/// it alone: no entry for `app` means no release holds its file, so no
/// notice, whatever `newest_release` says. A nest that predates the field
/// sends only `newest_release`, and the app compares that version alone.
pub fn newer_release_from_nest(
    current: &str,
    app: AppFile,
    newest_release: Option<&str>,
    newest_release_for: Option<&std::collections::BTreeMap<String, String>>,
) -> Option<String> {
    let newest = match newest_release_for {
        Some(per_app) => per_app.get(app.key())?.as_str(),
        None => newest_release?,
    }
    .trim_start_matches('v');
    fauna_core::version::is_newer(current, newest).then(|| format!("v{newest}"))
}

/// The notice an app signed in to several nests keeps: the newer of the tag
/// it already shows and the one a later sign-in's look found, so within one
/// run of the app the notice only ever moves up (`installers/README.md`
/// § Knowing a newer version is out → *Several nests*).
pub fn keep_the_newer(shown: Option<String>, found: Option<String>) -> Option<String> {
    match (shown, found) {
        (Some(shown), Some(found))
            if fauna_core::version::is_newer(
                shown.trim_start_matches('v'),
                found.trim_start_matches('v'),
            ) =>
        {
            Some(found)
        }
        (Some(shown), _) => Some(shown),
        (None, found) => found,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A nest that answers `fauna.nest.info` with `reply` (or fails), and
    /// counts the kinds it was asked — the look must ask exactly that one.
    struct Nest {
        reply: Result<NestInfoReply, &'static str>,
        asked: std::sync::Mutex<Vec<&'static str>>,
    }

    impl Nest {
        fn reporting(newest_release: Option<&str>) -> Self {
            Self {
                reply: Ok(NestInfoReply {
                    newest_release: newest_release.map(str::to_owned),
                    ..Default::default()
                }),
                asked: Default::default(),
            }
        }

        /// A nest that reports the per-app field beside the newest release.
        fn reporting_per_app(newest_release: &str, per_app: &[(&str, &str)]) -> Self {
            Self {
                reply: Ok(NestInfoReply {
                    newest_release: Some(newest_release.to_owned()),
                    newest_release_for: Some(
                        per_app
                            .iter()
                            .map(|(k, v)| (k.to_string(), v.to_string()))
                            .collect(),
                    ),
                    ..Default::default()
                }),
                asked: Default::default(),
            }
        }
    }

    impl RpcRequester for Nest {
        type Error = &'static str;
        async fn request<Req, Reply>(
            &self,
            kind: &'static str,
            _payload: Req,
        ) -> Result<Reply, Self::Error>
        where
            Req: serde::Serialize,
            Reply: serde::de::DeserializeOwned,
        {
            self.asked.lock().unwrap().push(kind);
            let reply = self.reply.clone()?;
            let bytes = fauna_protocol::encode_canonical(&reply).unwrap();
            Ok(fauna_protocol::decode_strict(&bytes).unwrap())
        }
    }

    #[tokio::test]
    async fn the_sign_in_look_reads_the_nests_newest_release_and_nothing_else() {
        let nest = Nest::reporting(Some("0.2.0"));
        assert_eq!(
            look_at_sign_in(&nest, "0.1.2", TUI).await,
            Some("v0.2.0".to_owned())
        );
        assert_eq!(*nest.asked.lock().unwrap(), vec!["fauna.nest.info"]);
    }

    #[tokio::test]
    async fn a_nest_that_says_nothing_or_nothing_newer_means_no_notice() {
        // An older nest, or one whose update check is off: no field.
        assert_eq!(
            look_at_sign_in(&Nest::reporting(None), "0.1.2", TUI).await,
            None
        );
        // At or behind the running version.
        assert_eq!(
            look_at_sign_in(&Nest::reporting(Some("0.1.2")), "0.1.2", TUI).await,
            None
        );
        assert_eq!(
            look_at_sign_in(&Nest::reporting(Some("0.1.0")), "0.1.2", TUI).await,
            None
        );
        // Not a version at all: no spurious notice.
        assert_eq!(
            look_at_sign_in(&Nest::reporting(Some("soon")), "0.1.2", TUI).await,
            None
        );
        // The read failed: silent.
        let unreachable = Nest {
            reply: Err("disconnected"),
            asked: Default::default(),
        };
        assert_eq!(look_at_sign_in(&unreachable, "0.1.2", TUI).await, None);
    }

    /// A nest whose newest release is a patch release of the nest alone
    /// reports it, and beside it each app's newest release holding its file:
    /// the app is offered its own, never the nest-only one.
    #[tokio::test]
    async fn the_sign_in_look_offers_only_a_release_holding_this_apps_file() {
        let nest = Nest::reporting_per_app("0.1.7", &[("tui-linux", "0.1.6")]);
        assert_eq!(
            look_at_sign_in(&nest, "0.1.5", TUI).await,
            Some("v0.1.6".to_owned())
        );
        let nest = Nest::reporting_per_app("0.1.7", &[("tui-linux", "0.1.6")]);
        assert_eq!(look_at_sign_in(&nest, "0.1.6", TUI).await, None);
        // No release holds this app's file: no notice, whatever is newest.
        let nest = Nest::reporting_per_app("0.1.7", &[("tui-linux", "0.1.6")]);
        assert_eq!(
            look_at_sign_in(&nest, "0.1.0", AppFile::MacosDesktop).await,
            None
        );
        let nest = Nest::reporting_per_app("0.1.7", &[]);
        assert_eq!(look_at_sign_in(&nest, "0.1.0", TUI).await, None);
    }

    #[test]
    fn several_nests_keep_the_newest_notice() {
        let v = |s: &str| Some(s.to_owned());
        assert_eq!(keep_the_newer(None, v("v0.2.0")), v("v0.2.0"));
        assert_eq!(keep_the_newer(v("v0.2.0"), v("v0.3.0")), v("v0.3.0"));
        // A later nest that knows less never moves the notice down or away.
        assert_eq!(keep_the_newer(v("v0.3.0"), v("v0.2.0")), v("v0.3.0"));
        assert_eq!(keep_the_newer(v("v0.3.0"), None), v("v0.3.0"));
        assert_eq!(keep_the_newer(None, None), None);
    }

    const TUI: AppFile = AppFile::TuiLinux;

    /// A release list in which `v0.2.0` holds the linux terminal app's file.
    const LIST: &str =
        r#"[{"tag_name":"v0.2.0","assets":[{"name":"fauna-tui-x86_64-linux.tar.gz"}]}]"#;

    async fn ask(current: &str, answer: Result<&str, &str>) -> NewerReleaseCheck {
        let answer = answer.map(str::to_owned).map_err(str::to_owned);
        check_for_newer_release(current, TUI, || async move { answer }).await
    }

    #[tokio::test]
    async fn the_asked_check_tells_its_three_answers_apart() {
        assert_eq!(
            ask("0.1.2", Ok(LIST)).await,
            NewerReleaseCheck::Newer {
                tag: "v0.2.0".to_owned()
            }
        );
        assert_eq!(ask("0.2.0", Ok(LIST)).await, NewerReleaseCheck::UpToDate);
        // A feed behind the running build is up to date too.
        assert_eq!(ask("0.3.0", Ok(LIST)).await, NewerReleaseCheck::UpToDate);
        // A newer release holding no file for this app (a nest-only patch
        // release) is no update: up to date.
        assert_eq!(
            ask(
                "0.1.2",
                Ok(r#"[{"tag_name":"v0.2.0","assets":[{"name":"fauna-nest-x86_64-linux"}]}]"#)
            )
            .await,
            NewerReleaseCheck::UpToDate
        );
        // The feed answered in JSON, just not with a release (a rate limit):
        // nothing newer to report, so up to date — the shared parse's reading.
        assert_eq!(
            ask("0.1.2", Ok(r#"{"message":"API rate limit"}"#)).await,
            NewerReleaseCheck::UpToDate
        );
        // No round trip, or a body that is not JSON at all: the user asked and
        // is told the check failed, never that they are up to date.
        assert_eq!(
            ask("0.1.2", Err("connection refused")).await,
            NewerReleaseCheck::Failed
        );
        assert_eq!(
            ask("0.1.2", Ok("<html>502</html>")).await,
            NewerReleaseCheck::Failed
        );
    }

    /// One HTTP answer from a loopback listener — the production round trip
    /// end to end, its origin the only thing moved.
    async fn serve_once(body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).await.unwrap();
            let request = String::from_utf8_lossy(&buf[..n]);
            assert!(
                request.starts_with("GET /repos/faunasocial/fauna/releases "),
                "{request}"
            );
            assert!(
                request
                    .to_ascii_lowercase()
                    .contains("user-agent: fauna-test/")
            );
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(reply.as_bytes()).await.unwrap();
        });
        origin
    }

    #[tokio::test]
    async fn the_http_check_reads_the_shared_endpoint_and_fails_out_loud() {
        let origin = serve_once(
            r#"[{"tag_name":"v9.9.9","assets":[{"name":"fauna-tui-x86_64-linux.tar.gz"}]}]"#,
        )
        .await;
        let http = reqwest::Client::new();
        assert_eq!(
            check_for_newer_release_over_http(&http, &origin, "fauna-test/0", "0.1.2", TUI).await,
            NewerReleaseCheck::Newer {
                tag: "v9.9.9".to_owned()
            }
        );
        let closed = {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            format!("http://{}", l.local_addr().unwrap())
        };
        assert_eq!(
            check_for_newer_release_over_http(&http, &closed, "fauna-test/0", "0.1.2", TUI).await,
            NewerReleaseCheck::Failed
        );
    }
}
