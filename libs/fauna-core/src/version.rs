//! Application release-version comparison + the canonical release source.
//!
//! Canonical, shared "is a newer release available?" semver check, used by the
//! client update-checkers (linux today; available to every app that polls a
//! release feed). Replaces the previously hand-rolled tuple parsers that had
//! drifted apart (lenient `u32` vs strict `u64`, opposite arg orders) and all
//! mishandled pre-release tags.
//!
//! Uses the [`semver`] crate so pre-release ordering and build metadata follow
//! the spec (`1.0.0-beta < 1.0.0 < 1.0.1`). Both inputs must be valid
//! `MAJOR.MINOR.PATCH` semver with **no** leading `v` (callers strip it). Any
//! parse failure is treated as "not newer" (`false`) — never prompt an update on
//! an unparseable version.
//!
//! Also home to [`RELEASE_REPO`], the single source of truth for *where* every
//! binary looks for releases, so the repo slug can never drift between checkers.

/// The canonical GitHub repository (`owner/name`) for Fauna releases.
///
/// Single source of truth for every update-checker — the `fauna-update`
/// self-update loop in `fauna-nest` and the linux desktop's
/// lightweight startup poll all read this, so a typo can never silently point
/// one binary at a nonexistent repo (the bug this constant retired: the linux
/// checker had hard-coded `fauna-social/fauna` while the rest used the correct
/// slug). Every release is published to `faunasocial/fauna`.
pub const RELEASE_REPO: &str = "faunasocial/fauna";

/// The GitHub REST endpoint that names the newest published release.
///
/// Every app's user-triggered "is a newer version out?" check reads this one
/// URL (the notify-only promise, `installers/README.md` § Knowing a newer
/// version is out); `base` is the API origin, `https://api.github.com` in
/// production, and the seam an e2e harness points at a stub feed.
pub fn latest_release_api_url(base: &str) -> String {
    format!(
        "{}/repos/{RELEASE_REPO}/releases/latest",
        base.trim_end_matches('/')
    )
}

/// The production API origin [`latest_release_api_url`] is called with.
pub const GITHUB_API_ORIGIN: &str = "https://api.github.com";

/// Where a user gets the release `tag` — the "here" in *"a newer version is
/// out, get it here"*: the release page every channel's artifacts hang off.
pub fn release_page_url(tag: &str) -> String {
    format!("https://github.com/{RELEASE_REPO}/releases/tag/{tag}")
}

/// The GitHub REST endpoint that lists the published releases, newest first
/// (its default page: thirty releases, many trains' worth).
///
/// The update notice reads this list, never `releases/latest` alone: the
/// newest release may be a patch release that ships the nest and no app, and
/// the one release `releases/latest` answers would then hide the earlier
/// release that holds the app's file (`installers/README.md` § Knowing a
/// newer version is out → *Only a release that holds this app's file*).
pub fn releases_api_url(base: &str) -> String {
    format!(
        "{}/repos/{RELEASE_REPO}/releases",
        base.trim_end_matches('/')
    )
}

/// An app the update notice is offered to, named by the file a release
/// carries for it — so "is there an update for me?" means "is there a newer
/// release holding my file?", never a version compared alone.
///
/// The terminal app is three entries because each operating system has its
/// own archive: a release that ships the linux archive alone is no update for
/// the macOS terminal app. The names are the release's own, as the downloads
/// table names them (`installer/downloads.json`, held to this table by a
/// test), with `{version}` standing for the release's version where a name
/// carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AppFile {
    /// The linux desktop app.
    LinuxDesktop,
    /// The windows desktop app.
    WindowsDesktop,
    /// The macOS desktop app.
    MacosDesktop,
    /// The terminal app on linux.
    TuiLinux,
    /// The terminal app on macOS.
    TuiMacos,
    /// The terminal app on windows.
    TuiWindows,
}

impl AppFile {
    /// Every app the notice is offered to.
    pub const ALL: [AppFile; 6] = [
        AppFile::LinuxDesktop,
        AppFile::WindowsDesktop,
        AppFile::MacosDesktop,
        AppFile::TuiLinux,
        AppFile::TuiMacos,
        AppFile::TuiWindows,
    ];

    /// The key the nest's per-app newest-release field uses for this app.
    pub fn key(self) -> &'static str {
        match self {
            AppFile::LinuxDesktop => "linux",
            AppFile::WindowsDesktop => "windows",
            AppFile::MacosDesktop => "macos",
            AppFile::TuiLinux => "tui-linux",
            AppFile::TuiMacos => "tui-macos",
            AppFile::TuiWindows => "tui-windows",
        }
    }

    /// The release file names that are this app's, one per architecture.
    pub fn file_names(self) -> &'static [&'static str] {
        match self {
            AppFile::LinuxDesktop => &[
                "fauna-desktop-x86_64-linux.tar.gz",
                "fauna-desktop-aarch64-linux.tar.gz",
            ],
            AppFile::WindowsDesktop => &["Fauna-Setup-x64.msi", "Fauna-Setup-arm64.msi"],
            AppFile::MacosDesktop => &["Fauna-{version}.dmg"],
            AppFile::TuiLinux => &[
                "fauna-tui-x86_64-linux.tar.gz",
                "fauna-tui-aarch64-linux.tar.gz",
            ],
            AppFile::TuiMacos => &[
                "fauna-tui-aarch64-darwin.tar.gz",
                "fauna-tui-x86_64-darwin.tar.gz",
            ],
            AppFile::TuiWindows => &["fauna-tui-x64-windows.zip", "fauna-tui-arm64-windows.zip"],
        }
    }

    /// The terminal app on the operating system this build targets.
    pub const fn tui_here() -> AppFile {
        if cfg!(target_os = "windows") {
            AppFile::TuiWindows
        } else if cfg!(target_os = "macos") {
            AppFile::TuiMacos
        } else {
            AppFile::TuiLinux
        }
    }

    /// Whether `file`, a file of the release `version` (no `v`), is this app's.
    pub fn holds(self, version: &str, file: &str) -> bool {
        self.file_names()
            .iter()
            .any(|name| name.replace("{version}", version) == file)
    }
}

/// One published release as the release list names it: its tag (with the
/// `v` GitHub spells it with) and the names of the files it carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedRelease {
    pub tag: String,
    pub files: Vec<String>,
}

impl PublishedRelease {
    /// The release's version, without the tag's `v`.
    pub fn version(&self) -> &str {
        self.tag.trim_start_matches('v')
    }

    /// Whether this release carries a file of `app`.
    pub fn holds(&self, app: AppFile) -> bool {
        let version = self.version();
        self.files.iter().any(|file| app.holds(version, file))
    }
}

/// Read the published releases out of the JSON body [`releases_api_url`]
/// answers with. Drafts, pre-releases and tags that are not semver are left
/// out: the releases `releases/latest` chooses among. `None` when the body
/// is not the endpoint's shape (an error object, or not JSON).
pub fn releases_from_list_json(body: &str) -> Option<Vec<PublishedRelease>> {
    let json: serde_json::Value = serde_json::from_str(body).ok()?;
    let flag = |release: &serde_json::Value, name: &str| {
        release
            .get(name)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    };
    Some(
        json.as_array()?
            .iter()
            .filter(|r| !flag(r, "draft") && !flag(r, "prerelease"))
            .filter_map(|r| {
                let tag = r.get("tag_name")?.as_str()?;
                semver::Version::parse(tag.trim_start_matches('v')).ok()?;
                let files = r
                    .get("assets")
                    .and_then(serde_json::Value::as_array)
                    .map(|assets| {
                        assets
                            .iter()
                            .filter_map(|a| a.get("name")?.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                Some(PublishedRelease {
                    tag: tag.to_owned(),
                    files,
                })
            })
            .collect(),
    )
}

/// The newest of `releases` by semver precedence, whatever files it carries.
pub fn newest_release<'a, I>(releases: I) -> Option<&'a PublishedRelease>
where
    I: IntoIterator<Item = &'a PublishedRelease>,
{
    releases.into_iter().reduce(|a, b| {
        if is_newer(a.version(), b.version()) {
            b
        } else {
            a
        }
    })
}

/// The newest of `releases` that holds a file of `app`: the one release the
/// update notice may offer that app.
pub fn newest_release_holding(
    releases: &[PublishedRelease],
    app: AppFile,
) -> Option<&PublishedRelease> {
    newest_release(releases.iter().filter(|r| r.holds(app)))
}

/// For every app, the version (no `v`) of the newest release holding its
/// file, keyed by [`AppFile::key`]: what a nest reports so that an app's
/// sign-in look offers only a release it can install. An app no release holds
/// a file for has no entry.
pub fn newest_release_per_app(
    releases: &[PublishedRelease],
) -> std::collections::BTreeMap<String, String> {
    AppFile::ALL
        .iter()
        .filter_map(|&app| {
            newest_release_holding(releases, app)
                .map(|r| (app.key().to_owned(), r.version().to_owned()))
        })
        .collect()
}

/// Read the release list [`releases_api_url`] answers with, and say whether
/// a release newer than `current` holds `app`'s file.
///
/// Returns that release's tag (with its leading `v`, as GitHub spells it)
/// when the newest release holding the app's file is strictly newer than
/// `current`; `None` when the body is not the endpoint's shape, no release
/// holds the app's file, or the one that does is not newer. Every failure
/// degrades to "no update", never to a spurious prompt (the [`is_newer`]
/// rule), and a newer release that holds no file for this app (a patch
/// release of the nest alone) is never offered. Shared so that no app parses
/// the feed on its own: what counts as newer, what the feed looks like and
/// which files are an app's are decided once.
pub fn newer_release_for_app_from_list_json(
    current: &str,
    app: AppFile,
    body: &str,
) -> Option<String> {
    let releases = releases_from_list_json(body)?;
    let release = newest_release_holding(&releases, app)?;
    is_newer(current, release.version()).then(|| release.tag.clone())
}

/// Returns `true` if `candidate` is a strictly newer release than `current`.
///
/// Both arguments are semver strings without a leading `v`. A parse failure on
/// either side returns `false` (the safe default: no spurious update prompt).
pub fn is_newer(current: &str, candidate: &str) -> bool {
    match (
        semver::Version::parse(current),
        semver::Version::parse(candidate),
    ) {
        // `cmp_precedence` follows semver *precedence* (build metadata ignored),
        // unlike `Ord`, which orders by build metadata to stay consistent with
        // `Eq`. Precedence is what "is a newer release?" actually means.
        (Ok(current), Ok(candidate)) => {
            candidate.cmp_precedence(&current) == std::cmp::Ordering::Greater
        }
        // Either side unparseable -> "not newer" (no spurious update prompt).
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::{RELEASE_REPO, is_newer};

    #[test]
    fn release_repo_is_canonical_owner_slash_name() {
        // `owner/name`, exactly one slash, no leading `v`/scheme/host.
        assert_eq!(RELEASE_REPO, "faunasocial/fauna");
        let (owner, name) = RELEASE_REPO
            .split_once('/')
            .expect("RELEASE_REPO must be `owner/name`");
        assert!(!owner.is_empty() && !name.is_empty());
        assert!(!name.contains('/'), "exactly one slash");
        // Guard the exact bug this constant retired: a hyphenated `fauna-social`
        // owner pointed the linux checker at a repo that does not exist.
        assert_eq!(owner, "faunasocial");
        assert!(!owner.contains('-'));
    }

    #[test]
    fn newer_patch_minor_major() {
        assert!(is_newer("1.2.3", "1.2.4"));
        assert!(is_newer("1.2.3", "1.3.0"));
        assert!(is_newer("1.2.3", "2.0.0"));
    }

    #[test]
    fn equal_is_not_newer() {
        assert!(!is_newer("1.2.3", "1.2.3"));
        assert!(!is_newer("0.1.0", "0.1.0"));
    }

    #[test]
    fn older_is_not_newer() {
        assert!(!is_newer("1.2.4", "1.2.3"));
        assert!(!is_newer("2.0.0", "1.9.9"));
        assert!(!is_newer("1.3.0", "1.2.9"));
    }

    #[test]
    fn double_digit_components_compare_numerically() {
        // Tuple/lexical parsers that don't widen would get this wrong.
        assert!(is_newer("1.9.0", "1.10.0"));
        assert!(!is_newer("1.10.0", "1.9.0"));
    }

    #[test]
    fn prerelease_orders_below_release() {
        // Per semver: a pre-release is older than its release.
        assert!(is_newer("1.0.0-beta", "1.0.0"));
        assert!(!is_newer("1.0.0", "1.0.0-beta"));
        // ...and pre-releases order among themselves.
        assert!(is_newer("1.0.0-alpha", "1.0.0-beta"));
        assert!(is_newer("1.0.0-rc1", "1.0.0"));
    }

    #[test]
    fn build_metadata_is_ignored() {
        assert!(!is_newer("1.2.3", "1.2.3+build.9"));
        assert!(!is_newer("1.2.3+build.1", "1.2.3+build.2"));
    }

    #[test]
    fn missing_component_fails_to_not_newer() {
        // "1.3" is not valid semver -> treated as not-newer (no spurious prompt),
        // even though it would look "newer" than "1.2.0" to a lenient parser.
        assert!(!is_newer("1.2.0", "1.3"));
        assert!(!is_newer("1.3", "1.2.0"));
    }

    #[test]
    fn garbage_input_is_not_newer() {
        assert!(!is_newer("1.2.3", "not-a-version"));
        assert!(!is_newer("", "1.2.3"));
        assert!(!is_newer("1.2.3", ""));
    }

    #[test]
    fn leading_v_is_not_stripped_here() {
        // Callers strip the leading 'v'; "v1.2.4" is not valid semver, so a
        // forgotten strip degrades safely to "no update" rather than misparsing.
        assert!(!is_newer("1.2.3", "v1.2.4"));
    }

    #[test]
    fn latest_release_url_is_the_repo_endpoint_on_the_given_origin() {
        assert_eq!(
            super::latest_release_api_url(super::GITHUB_API_ORIGIN),
            "https://api.github.com/repos/faunasocial/fauna/releases/latest"
        );
        // A stub feed's origin, with or without a trailing slash.
        assert_eq!(
            super::latest_release_api_url("http://127.0.0.1:8123/"),
            "http://127.0.0.1:8123/repos/faunasocial/fauna/releases/latest"
        );
    }

    #[test]
    fn release_page_url_names_the_tag() {
        assert_eq!(
            super::release_page_url("v0.2.0"),
            "https://github.com/faunasocial/fauna/releases/tag/v0.2.0"
        );
    }

    /// A release list body, one `(tag, files)` per release.
    fn list(releases: &[(&str, &[&str])]) -> String {
        let items: Vec<serde_json::Value> = releases
            .iter()
            .map(|(tag, files)| {
                let assets: Vec<_> = files
                    .iter()
                    .map(|f| serde_json::json!({ "name": f }))
                    .collect();
                serde_json::json!({
                    "tag_name": tag,
                    "draft": false,
                    "prerelease": false,
                    "assets": assets,
                })
            })
            .collect();
        serde_json::Value::Array(items).to_string()
    }

    const TUI: &[&str] = &[
        "fauna-tui-aarch64-linux.tar.gz",
        "fauna-tui-x86_64-linux.tar.gz",
    ];
    const NEST_ONLY: &[&str] = &["fauna-nest-aarch64-linux.tar.gz", "SHA256SUMS"];

    #[test]
    fn releases_url_is_the_repo_list_on_the_given_origin() {
        assert_eq!(
            super::releases_api_url(super::GITHUB_API_ORIGIN),
            "https://api.github.com/repos/faunasocial/fauna/releases"
        );
        assert_eq!(
            super::releases_api_url("http://127.0.0.1:8123/"),
            "http://127.0.0.1:8123/repos/faunasocial/fauna/releases"
        );
    }

    #[test]
    fn a_newest_release_with_no_file_for_the_app_is_never_offered() {
        use super::{AppFile, newer_release_for_app_from_list_json as newer};
        // A nest-only patch release is newest; the release before it holds
        // the app's file and is newer than what the app runs: that one.
        let body = list(&[("v0.1.7", NEST_ONLY), ("v0.1.6", TUI), ("v0.1.5", TUI)]);
        assert_eq!(
            newer("0.1.5", AppFile::TuiLinux, &body),
            Some("v0.1.6".to_owned())
        );
        // The app already runs the newest release holding its file: nothing.
        assert_eq!(newer("0.1.6", AppFile::TuiLinux, &body), None);
        // The nest-only release alone offers nothing.
        let only_nest = list(&[("v0.1.7", NEST_ONLY)]);
        assert_eq!(newer("0.1.6", AppFile::TuiLinux, &only_nest), None);
        // Another operating system's archive is not this app's file.
        assert_eq!(newer("0.1.5", AppFile::TuiMacos, &body), None);
    }

    #[test]
    fn the_newest_release_holding_the_file_is_offered() {
        use super::{AppFile, newer_release_for_app_from_list_json as newer};
        let body = list(&[("v0.1.5", TUI), ("v0.2.0", TUI), ("v0.1.9", TUI)]);
        assert_eq!(
            newer("0.1.5", AppFile::TuiLinux, &body),
            Some("v0.2.0".to_owned())
        );
        assert_eq!(newer("0.2.0", AppFile::TuiLinux, &body), None);
        assert_eq!(newer("0.3.0", AppFile::TuiLinux, &body), None);
        // A file name carrying the version matches that release's version only.
        let dmg = list(&[
            ("v0.2.0", &["Fauna-0.2.0.dmg"]),
            ("v0.2.1", &["Fauna-0.2.0.dmg"]),
        ]);
        assert_eq!(
            newer("0.1.0", AppFile::MacosDesktop, &dmg),
            Some("v0.2.0".to_owned())
        );
    }

    #[test]
    fn drafts_prereleases_and_bad_bodies_are_no_update() {
        use super::{AppFile, newer_release_for_app_from_list_json as newer};
        let body = serde_json::json!([
            {"tag_name": "v0.3.0", "draft": true, "assets": [{"name": TUI[0]}]},
            {"tag_name": "v0.2.0", "prerelease": true, "assets": [{"name": TUI[0]}]},
            {"tag_name": "nightly", "assets": [{"name": TUI[0]}]},
            {"tag_name": "v0.1.0", "assets": [{"name": TUI[0]}]},
        ])
        .to_string();
        assert_eq!(
            newer("0.0.9", AppFile::TuiLinux, &body),
            Some("v0.1.0".to_owned())
        );
        // Not the endpoint's shape → no update, never a panic.
        assert_eq!(newer("0.1.2", AppFile::TuiLinux, "not json"), None);
        assert_eq!(
            newer("0.1.2", AppFile::TuiLinux, r#"{"message":"rate limit"}"#),
            None
        );
        assert_eq!(super::releases_from_list_json(r#"{"message":"x"}"#), None);
        // A release with no assets list holds nobody's file.
        assert_eq!(
            newer("0.1.0", AppFile::TuiLinux, r#"[{"tag_name":"v0.2.0"}]"#),
            None
        );
    }

    #[test]
    fn the_per_app_newest_names_each_apps_own_release() {
        let releases = super::releases_from_list_json(&list(&[
            ("v0.1.7", NEST_ONLY),
            (
                "v0.1.6",
                &["fauna-tui-x86_64-linux.tar.gz", "Fauna-Setup-x64.msi"],
            ),
            ("v0.1.5", &["Fauna-0.1.5.dmg"]),
        ]))
        .unwrap();
        assert_eq!(super::newest_release(&releases).unwrap().tag, "v0.1.7");
        let want: std::collections::BTreeMap<String, String> = [
            ("tui-linux", "0.1.6"),
            ("windows", "0.1.6"),
            ("macos", "0.1.5"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        assert_eq!(super::newest_release_per_app(&releases), want);
    }

    /// [`super::AppFile::file_names`] is the downloads table's app files,
    /// exactly: a file added to or dropped from a release moves both, or this
    /// fails.
    #[test]
    fn app_files_are_the_downloads_tables_files() {
        use super::AppFile;
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../installer/downloads.json"
        );
        let table: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let cell = |row: &str, column: &str| -> Vec<String> {
            let row_json = table["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["label"] == row)
                .unwrap_or_else(|| panic!("downloads.json has no {row} row"));
            let mut files: Vec<String> = row_json["cells"][column]
                .as_array()
                .unwrap_or_else(|| panic!("downloads.json {row} has no {column} cell"))
                .iter()
                .map(|f| f["file"].as_str().unwrap().to_owned())
                .collect();
            files.sort();
            files
        };
        for (app, row, column) in [
            (AppFile::LinuxDesktop, "Desktop", "linux"),
            (AppFile::WindowsDesktop, "Desktop", "windows"),
            (AppFile::MacosDesktop, "Desktop", "macos"),
            (AppFile::TuiLinux, "Terminal and CLI", "linux"),
            (AppFile::TuiMacos, "Terminal and CLI", "macos"),
            (AppFile::TuiWindows, "Terminal and CLI", "windows"),
        ] {
            let mut ours: Vec<String> = app.file_names().iter().map(|s| s.to_string()).collect();
            ours.sort();
            assert_eq!(ours, cell(row, column), "{app:?}");
        }
    }
}
