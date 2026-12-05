//! UniFFI façade for the `fauna.bridges.*` Layer-3 Bridge Management
//! WS-RPC kinds — list / link / unlink / settings / follows / feeds, the
//! surface clients drive from the Bridges page.
//!
//! [`FfiBridgesClient`] wraps `fauna_client_bridges::BridgesClient`; the
//! mirror records below are the FFI-visible shape of
//! `fauna_protocol::bridges_ui::*`. Dynamic per-bridge values (a setting's
//! value, a follow's `extra` blob) cross as [`FfiCborValue`] so the wire
//! stays self-describing without a client-side CBOR codec. The
//! Rust-native Linux app (`apps/fauna-linux/src/views/bridges/`) calls
//! the same `BridgesClient` directly.
//!
//! Protocol → FFI conversions are `TryFrom` (a non-text CBOR map key or an
//! out-of-`i64` integer in a setting value is a typed error). FFI → protocol
//! conversions are exhaustive matches, so a new field on a `bridges_ui`
//! type is a compile error here (mirror-drift guard, priority #1/#4).

use std::sync::Arc;

use fauna_client::NestClient;
use fauna_client_bridges::bridges_ui::{
    BridgeFollow, BridgeIdentity, BridgeLinkField, BridgeLinkMode, BridgeSetting,
    BridgeSettingOption, BridgeStatus, FeedSubscription, LinkReply,
};
use fauna_client_bridges::{BridgesClient, FollowRequestRow, follow_request_row};

use crate::cbor::FfiCborValue;
use crate::{FfiError, stringify};

/// UniFFI face of [`fauna_client_bridges::nostr_key_source_label`] — the shared
/// Nostr signing-mode → label map (`generated`/`imported`/`remote`/`nip07` →
/// `nostr.account.mode_*`, an unknown/not-linked value verbatim), returned as a
/// [`LocalizedText`](fauna_core::localized::LocalizedText) each app resolves
/// through its own i18n runtime. Lifts the per-app raw-enum `Text(mode)`
/// renders onto one source of truth so every app with the Nostr page shows the
/// same label (priority #2/#4); the Signing Mode row (`NostrSettingsView`)
/// renders it. See `docs/goal/ui/nostr.md` § Signing-mode display.
///
/// Gated behind `value-format` for the SAME reason as `reminder_label` /
/// `rsvp_status_label` (caldav_client.rs): a bare `fauna_core::LocalizedText`
/// crosses the boundary, which `uniffi-bindgen-go` emits as an uncompilable
/// cross-namespace import in the Go mail-bridge's `--no-default-features` build
/// (no Nostr UI there, so dropping it is harmless → no `mail-bridge-ffi` regen).
#[cfg(feature = "value-format")]
#[uniffi::export]
pub fn nostr_key_source_label(mode: String) -> fauna_core::localized::LocalizedText {
    fauna_client_bridges::nostr_key_source_label(&mode)
}

/// UniFFI face of [`fauna_client_bridges::nostr_link_mode_label`] — the
/// Nostr link-*request*-mode (`generate`/`import`/`remote`/`nip07`) → label
/// map, the request-mode twin of [`nostr_key_source_label`] above. Android /
/// windows / apple each hand-write their own `generate`/`import`/`remote` →
/// label match for the `nostr-link-mode` picker (`docs/goal/ui/nostr.md` §
/// Account linking); this is the shared source they can call instead. Linux
/// and tui call `fauna_client_bridges::nostr_link_mode_label` directly
/// (native Rust, no FFI hop).
///
/// Gated behind `value-format` for the SAME reason as
/// [`nostr_key_source_label`].
#[cfg(feature = "value-format")]
#[uniffi::export]
pub fn nostr_link_mode_label(mode: String) -> fauna_core::localized::LocalizedText {
    fauna_client_bridges::nostr_link_mode_label(&mode)
}

/// UniFFI face of [`fauna_client_bridges::nostr_content_toggle_options`] — the
/// five Nostr content-publishing toggles as one table
/// (`docs/goal/ui/nostr.md` § Where logic lives), each row carrying its wire
/// settings key, its `ui.yaml` element id, the nest-matching default, and its
/// title + optional subtitle. Android / apple / windows render straight off
/// this instead of each hand-writing the same five rows; linux and tui call
/// `fauna_client_bridges::nostr_content_toggle_options` directly (native Rust,
/// no FFI hop), and web has the `nostrContentToggleOptions` wasm twin.
///
/// Gated behind `value-format` for the SAME reason as
/// [`nostr_key_source_label`]: the rows carry
/// [`LocalizedText`](fauna_core::localized::LocalizedText), which
/// `uniffi-bindgen-go` emits as an uncompilable cross-namespace import in the
/// Go mail-bridge's `--no-default-features` build. The bridge renders no Nostr
/// settings screen, so dropping it there is harmless → no `mail-bridge-ffi`
/// regen.
#[cfg(feature = "value-format")]
#[uniffi::export]
pub fn nostr_content_toggle_options() -> Vec<FfiBridgeToggleOption> {
    fauna_client_bridges::nostr_content_toggle_options()
        .into_iter()
        .map(FfiBridgeToggleOption::from)
        .collect()
}

/// UniFFI face of [`fauna_client_bridges::is_unified_bridges_page_bridge`] —
/// whether a `fauna.bridges.list` row belongs on the unified Bridges page
/// (`bridges.md` § Scope; Nostr has its own dedicated page). A plain `bool`,
/// so no `value-format` gating concern.
#[uniffi::export]
pub fn is_unified_bridges_page_bridge(id: String) -> bool {
    fauna_client_bridges::is_unified_bridges_page_bridge(&id)
}

/// UniFFI face of [`fauna_client_bridges::SettingControl`] — which control a
/// bridge setting paints.
#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FfiSettingControl {
    Toggle,
    Select,
    Number,
    Text,
    /// A `setting_type` this build predates: a read-only "label: value" line.
    Unknown,
}

impl From<fauna_client_bridges::SettingControl> for FfiSettingControl {
    fn from(c: fauna_client_bridges::SettingControl) -> Self {
        use fauna_client_bridges::SettingControl as C;
        match c {
            C::Toggle => Self::Toggle,
            C::Select => Self::Select,
            C::Number => Self::Number,
            C::Text => Self::Text,
            C::Unknown => Self::Unknown,
        }
    }
}

/// UniFFI face of [`fauna_client_bridges::setting_control`] — the shared
/// `BridgeSetting.setting_type` → control classifier (`bridges.md` § Bridge
/// settings), so no app hand-lists the spellings providers use.
#[uniffi::export]
pub fn setting_control(setting_type: String) -> FfiSettingControl {
    fauna_client_bridges::setting_control(&setting_type).into()
}

/// UniFFI face of [`fauna_client_bridges::LinkBlock`] — why a bridge's Link
/// control is not actionable.
#[derive(uniffi::Enum, Clone, Debug, PartialEq, Eq)]
pub enum FfiLinkBlock {
    /// The nest's own explanation of a `provider.status()` failure. Render
    /// `message` verbatim — never swap in a localized generic string.
    ProviderError { message: String },
    /// No declared mode applies on this platform; render the localized
    /// `bridges.no_link_method`.
    NoApplicableMode,
}

/// UniFFI face of [`fauna_client_bridges::follow_display`] — a follow's
/// display name: the petname if set and non-blank, else the raw external id
/// (the Nostr `follow_display` convention already shared by linux and tui).
/// Takes the two fields the rule reads rather than a full [`FfiBridgeFollow`]
/// — same predicate-shaped rationale as [`bridge_mode_applies`] below: no
/// caller needs to build the FFI mirror record just to compute a label.
#[uniffi::export]
pub fn follow_display(id: String, petname: Option<String>) -> String {
    fauna_client_bridges::follow_display(&BridgeFollow {
        id,
        petname,
        created_at: None,
        extra: None,
        unknown_keys: Default::default(),
    })
}

/// UniFFI face of [`fauna_client_bridges::mode_applies`] — does one declared
/// link mode apply on `platform`? A mode with no `platform` is universal; a
/// scoped one applies only on the app whose **canonical name** it names
/// (`linux`/`windows`/`macos`/`ios`/`android`/`web`/`tui` — the ui.yaml
/// vocabulary; the shared module's docs own the rule and the retired
/// `"desktop"` alias's story).
///
/// Predicate-shaped on purpose: every native shell decodes bridges into its
/// OWN model types (windows' C# `BridgeInfo`, apple's FaunaKit structs), so a
/// batch filter over [`FfiBridgeLinkMode`] would force each caller to map its
/// list into the FFI record and back just to drop an element. A per-mode
/// `bool` needs no mapping — the caller's filter keeps its list type and swaps
/// only the condition, which is exactly the piece that was hand-written seven
/// times. Runtime capability checks (web's nip07 extension probe) stay
/// caller-local, ANDed after this.
#[uniffi::export]
pub fn bridge_mode_applies(mode_platform: Option<String>, platform: String) -> bool {
    fauna_client_bridges::mode_applies(mode_platform.as_deref(), &platform)
}

/// UniFFI face of [`fauna_client_bridges::link_block`] — `None` means the Link
/// control is actionable (`bridges.md` § Errors & edge cases).
///
/// Takes the two `BridgeStatus` fields the rule actually reads rather than the
/// whole [`FfiBridgeStatus`]: UniFFI records cross by value, so passing the full
/// row (with its settings and modes vectors) would copy the entire bridge on
/// every render just to look at two fields. `applicable_modes` is the count
/// *after* the caller's own platform filter — the string-match half of which is
/// [`bridge_mode_applies`] above; only platform identity and runtime capability
/// checks stay local.
#[uniffi::export]
pub fn bridge_link_block(
    linked: bool,
    error: Option<String>,
    applicable_modes: u32,
) -> Option<FfiLinkBlock> {
    fauna_client_bridges::link_block_of(linked, error.as_deref(), applicable_modes as usize).map(
        |b| match b {
            fauna_client_bridges::LinkBlock::ProviderError(why) => FfiLinkBlock::ProviderError {
                message: why.to_string(),
            },
            fauna_client_bridges::LinkBlock::NoApplicableMode => FfiLinkBlock::NoApplicableMode,
        },
    )
}

/// A bridge card's Link control: the shared
/// [`fauna_client_bridges::bridge_link_possibility`]'s rule over the same
/// three fields [`bridge_link_block`] takes — possible where no block applies,
/// else blocked by the block's reason (the nest's own explanation verbatim, or
/// the generic no-method sentence; `bridges.md` § Errors & edge cases, rule 4,
/// *One answer for the button*). The Link action asks it again and refuses with
/// the same reason. Gated `value-format` for the bare-`fauna_core`-type reason
/// [`crate::offline::offline_possibility`] gives.
#[cfg(feature = "value-format")]
#[uniffi::export]
pub fn bridge_link_possibility(
    linked: bool,
    error: Option<String>,
    applicable_modes: u32,
) -> fauna_core::possibility::Possibility {
    fauna_client_bridges::bridge_link_possibility_of(
        linked,
        error.as_deref(),
        applicable_modes as usize,
    )
}

/// UniFFI face of [`fauna_client_bridges::bridge_card_title`] — a Bridges page
/// network row's title: `"<emoji> <name>"` when the row declares a glyph (a
/// consented bridge app's), the bare name otherwise (`bridges.md` § Coverage
/// contract, outcome 11). Field-shaped like [`bridge_link_block`]: pass the
/// row's `name` and `glyph`, so no shell rebuilds the record to get a title.
/// The emoji comes from the one `SourceGlyph::emoji` map — no app keeps its own.
#[uniffi::export]
pub fn bridge_card_title(name: String, glyph: Option<String>) -> String {
    fauna_client_bridges::bridge_card_title_of(&name, glyph.as_deref())
}

// ── Record mirrors ─────────────────────────────────────────────────────

/// FFI mirror of [`fauna_client_bridges::BridgeToggleOption`] — one row of a
/// bridge-settings boolean-toggle catalog. `value-format`-gated with its
/// producer above, both because it carries `LocalizedText` and because nothing
/// else references it.
#[cfg(feature = "value-format")]
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiBridgeToggleOption {
    pub key: String,
    pub ui_id: String,
    /// Spelled `default_on`, not `default`, all the way from the shared type —
    /// `default` is a keyword in both C# and Swift, so the bare name would
    /// reach those two apps escaped rather than as written. See
    /// [`fauna_client_bridges::BridgeToggleOption::default_on`].
    pub default_on: bool,
    pub label: fauna_core::localized::LocalizedText,
    pub subtitle: Option<fauna_core::localized::LocalizedText>,
}

#[cfg(feature = "value-format")]
impl From<fauna_client_bridges::BridgeToggleOption> for FfiBridgeToggleOption {
    fn from(o: fauna_client_bridges::BridgeToggleOption) -> Self {
        FfiBridgeToggleOption {
            key: o.key,
            ui_id: o.ui_id,
            default_on: o.default_on,
            label: o.label,
            subtitle: o.subtitle,
        }
    }
}

/// FFI mirror of [`fauna_protocol::bridges_ui::BridgeIdentity`].
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiBridgeIdentity {
    pub label: String,
    pub value: String,
    pub display: String,
}

impl From<BridgeIdentity> for FfiBridgeIdentity {
    fn from(i: BridgeIdentity) -> Self {
        FfiBridgeIdentity {
            label: i.label,
            value: i.value,
            display: i.display,
        }
    }
}

/// FFI mirror of [`fauna_protocol::bridges_ui::BridgeSettingOption`].
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FfiBridgeSettingOption {
    pub value: FfiCborValue,
    pub label: String,
}

impl TryFrom<BridgeSettingOption> for FfiBridgeSettingOption {
    type Error = FfiError;

    fn try_from(o: BridgeSettingOption) -> Result<Self, FfiError> {
        Ok(FfiBridgeSettingOption {
            value: FfiCborValue::try_from(o.value)?,
            label: o.label,
        })
    }
}

/// FFI mirror of [`fauna_protocol::bridges_ui::BridgeSetting`].
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FfiBridgeSetting {
    pub key: String,
    pub label: String,
    pub setting_type: String,
    pub value: FfiCborValue,
    pub options: Option<Vec<FfiBridgeSettingOption>>,
}

impl TryFrom<BridgeSetting> for FfiBridgeSetting {
    type Error = FfiError;

    fn try_from(s: BridgeSetting) -> Result<Self, FfiError> {
        let options = match s.options {
            Some(opts) => Some(
                opts.into_iter()
                    .map(FfiBridgeSettingOption::try_from)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            None => None,
        };
        Ok(FfiBridgeSetting {
            key: s.key,
            label: s.label,
            setting_type: s.setting_type,
            value: FfiCborValue::try_from(s.value)?,
            options,
        })
    }
}

/// FFI mirror of [`fauna_protocol::bridges_ui::BridgeLinkField`].
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiBridgeLinkField {
    pub key: String,
    pub label: String,
    pub field_type: String,
    pub placeholder: Option<String>,
}

impl From<BridgeLinkField> for FfiBridgeLinkField {
    fn from(f: BridgeLinkField) -> Self {
        FfiBridgeLinkField {
            key: f.key,
            label: f.label,
            field_type: f.field_type,
            placeholder: f.placeholder,
        }
    }
}

/// FFI mirror of [`fauna_protocol::bridges_ui::BridgeLinkMode`].
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiBridgeLinkMode {
    pub mode: String,
    pub label: String,
    pub client_action: Option<String>,
    pub platform: Option<String>,
    pub fields: Vec<FfiBridgeLinkField>,
}

impl From<BridgeLinkMode> for FfiBridgeLinkMode {
    fn from(m: BridgeLinkMode) -> Self {
        FfiBridgeLinkMode {
            mode: m.mode,
            label: m.label,
            client_action: m.client_action,
            platform: m.platform,
            fields: m.fields.into_iter().map(Into::into).collect(),
        }
    }
}

/// FFI mirror of [`fauna_protocol::bridges_ui::BridgeStatus`].
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FfiBridgeStatus {
    pub id: String,
    pub name: String,
    pub available: bool,
    pub linked: bool,
    pub identity: Option<FfiBridgeIdentity>,
    pub mode: Option<String>,
    pub settings: Vec<FfiBridgeSetting>,
    pub supports_follows: bool,
    /// `BridgeStatus.supports_follow_requests` — gates the card's *Follow
    /// requests* section (`bridges.md` § Follow requests).
    pub supports_follow_requests: bool,
    pub link_modes: Option<Vec<FfiBridgeLinkMode>>,
    pub error: Option<String>,
    /// `BridgeStatus.glyph` — a consented bridge app's declared `SourceGlyph`
    /// id, `None` on a first-party row. Feed it to [`bridge_card_title`]; never
    /// map it to an emoji per app. Last and defaulted, so existing positional
    /// constructions in the bindings keep compiling.
    #[uniffi(default = None)]
    pub glyph: Option<String>,
}

impl TryFrom<BridgeStatus> for FfiBridgeStatus {
    type Error = FfiError;

    fn try_from(s: BridgeStatus) -> Result<Self, FfiError> {
        Ok(FfiBridgeStatus {
            id: s.id,
            name: s.name,
            available: s.available,
            linked: s.linked,
            identity: s.identity.map(Into::into),
            mode: s.mode,
            settings: s
                .settings
                .into_iter()
                .map(FfiBridgeSetting::try_from)
                .collect::<Result<Vec<_>, _>>()?,
            supports_follows: s.supports_follows,
            supports_follow_requests: s.supports_follow_requests,
            link_modes: s
                .link_modes
                .map(|modes| modes.into_iter().map(Into::into).collect()),
            error: s.error,
            glyph: s.glyph,
        })
    }
}

/// FFI mirror of [`fauna_protocol::bridges_ui::LinkReply`].
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiLinkReply {
    pub linked: bool,
    pub identity: Option<FfiBridgeIdentity>,
    pub redirect_url: Option<String>,
}

impl From<LinkReply> for FfiLinkReply {
    fn from(r: LinkReply) -> Self {
        FfiLinkReply {
            linked: r.linked,
            identity: r.identity.map(Into::into),
            redirect_url: r.redirect_url,
        }
    }
}

/// UniFFI face of [`LinkReply::safe_redirect_url`]: the OAuth page a link reply
/// asks the app to open, only when it is `https://` (the nest's URL is
/// untrusted). The one check, shared by every app that opens it.
#[uniffi::export]
pub fn link_reply_safe_redirect_url(reply: FfiLinkReply) -> Option<String> {
    LinkReply {
        linked: reply.linked,
        identity: None,
        redirect_url: reply.redirect_url,
        extra: Default::default(),
    }
    .safe_redirect_url()
    .map(str::to_string)
}

/// FFI mirror of [`fauna_protocol::bridges_ui::BridgeFollow`].
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FfiBridgeFollow {
    pub id: String,
    pub petname: Option<String>,
    pub created_at: Option<i64>,
    pub extra: Option<FfiCborValue>,
}

impl TryFrom<BridgeFollow> for FfiBridgeFollow {
    type Error = FfiError;

    fn try_from(f: BridgeFollow) -> Result<Self, FfiError> {
        Ok(FfiBridgeFollow {
            id: f.id,
            petname: f.petname,
            created_at: f.created_at,
            extra: f.extra.map(FfiCborValue::try_from).transpose()?,
        })
    }
}

/// One row of a bridge card's *Follow requests* list — the UniFFI face of
/// [`fauna_client_bridges::FollowRequestRow`]. `display` is the one line a row
/// paints ([`FollowRequestRow::display`]); `id` is what Approve and Refuse hand
/// back.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiFollowRequestRow {
    pub id: String,
    pub address: String,
    pub name: Option<String>,
    pub display: String,
}

impl From<FollowRequestRow> for FfiFollowRequestRow {
    fn from(r: FollowRequestRow) -> Self {
        let display = r.display();
        FfiFollowRequestRow {
            id: r.id,
            address: r.address,
            name: r.name,
            display,
        }
    }
}

/// FFI mirror of [`fauna_protocol::bridges_ui::FeedSubscription`].
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiFeedSubscription {
    pub id: i64,
    pub bridge: String,
    pub feed_uri: String,
    pub name: String,
    pub created_at: i64,
}

impl From<FeedSubscription> for FfiFeedSubscription {
    fn from(s: FeedSubscription) -> Self {
        FfiFeedSubscription {
            id: s.id,
            bridge: s.bridge,
            feed_uri: s.feed_uri,
            name: s.name,
            created_at: s.created_at,
        }
    }
}

// ── FfiBridgesClient ───────────────────────────────────────────────────

/// UniFFI handle for the `fauna.bridges.*` kinds. Construct via
/// [`crate::nest_client::FfiNestClient::bridges`]; methods are exposed to
/// Swift as `async throws` and Kotlin as `suspend fun`.
#[derive(uniffi::Object)]
pub struct FfiBridgesClient {
    nest: Arc<NestClient>,
}

impl FfiBridgesClient {
    pub(crate) fn from_nest(nest: Arc<NestClient>) -> Arc<Self> {
        Arc::new(Self { nest })
    }

    fn client(&self) -> BridgesClient<Arc<NestClient>> {
        BridgesClient::new(Arc::clone(&self.nest))
    }

    /// [`Self::add_follow_or_queue`] through an explicit queue.
    async fn add_follow_through(
        &self,
        queue: Option<&dyn fauna_core::offline_intent::OfflineIntentQueue>,
        bridge_id: String,
        id: String,
        petname: Option<String>,
        extra: Option<FfiCborValue>,
    ) -> Result<bool, FfiError> {
        self.client()
            .add_follow_or_queue(queue, bridge_id, id, petname, extra.map(Into::into))
            .await
            .map(crate::family::queued)
            .map_err(crate::family::compose_err)
    }

    /// [`Self::remove_follow_or_queue`] through an explicit queue.
    async fn remove_follow_through(
        &self,
        queue: Option<&dyn fauna_core::offline_intent::OfflineIntentQueue>,
        bridge_id: String,
        follow_id: String,
    ) -> Result<bool, FfiError> {
        self.client()
            .remove_follow_or_queue(queue, bridge_id, follow_id)
            .await
            .map(crate::family::queued)
            .map_err(crate::family::compose_err)
    }
}

#[fauna_uniffi_async::export]
impl FfiBridgesClient {
    /// `fauna.bridges.list`
    pub async fn list(&self) -> Result<Vec<FfiBridgeStatus>, FfiError> {
        let reply = self.client().list().await.map_err(stringify)?;
        reply
            .bridges
            .into_iter()
            .map(FfiBridgeStatus::try_from)
            .collect()
    }

    /// `fauna.bridges.link` — `forbid_replay` at 30 s. `params` carries the
    /// per-mode field values (see the link-mode metadata in
    /// [`FfiBridgeStatus::link_modes`]).
    pub async fn link(
        &self,
        bridge_id: String,
        mode: String,
        params: FfiCborValue,
    ) -> Result<FfiLinkReply, FfiError> {
        let reply = self
            .client()
            .link(bridge_id, mode, params.into())
            .await
            .map_err(stringify)?;
        Ok(reply.into())
    }

    /// `fauna.bridges.unlink`
    pub async fn unlink(&self, bridge_id: String) -> Result<(), FfiError> {
        self.client().unlink(bridge_id).await.map_err(stringify)
    }

    /// `fauna.bridges.set_settings`
    pub async fn set_settings(
        &self,
        bridge_id: String,
        settings: FfiCborValue,
    ) -> Result<(), FfiError> {
        self.client()
            .set_settings(bridge_id, settings.into())
            .await
            .map_err(stringify)
    }

    /// `fauna.bridges.list_follows`
    pub async fn list_follows(&self, bridge_id: String) -> Result<Vec<FfiBridgeFollow>, FfiError> {
        let reply = self
            .client()
            .list_follows(bridge_id)
            .await
            .map_err(stringify)?;
        reply
            .follows
            .into_iter()
            .map(FfiBridgeFollow::try_from)
            .collect()
    }

    /// `fauna.bridges.add_follow` — `forbid_replay`.
    pub async fn add_follow(
        &self,
        bridge_id: String,
        id: String,
        petname: Option<String>,
        extra: Option<FfiCborValue>,
    ) -> Result<(), FfiError> {
        self.client()
            .add_follow(bridge_id, id, petname, extra.map(Into::into))
            .await
            .map_err(stringify)
    }

    /// `fauna.bridges.remove_follow`
    pub async fn remove_follow(
        &self,
        bridge_id: String,
        follow_id: String,
    ) -> Result<(), FfiError> {
        self.client()
            .remove_follow(bridge_id, follow_id)
            .await
            .map_err(stringify)
    }

    /// [`Self::add_follow`] sent now or queued with no nest (the
    /// `OfflineQueued` composer, `account-offline-mutation.md` § The
    /// offline-mutation contract), over the device outbox the first connection
    /// word wired (`offline_outbox::DEVICE`), scoped to the followed account.
    /// `true` = queued: the follow is not on the nest's list until the drain,
    /// so a caller clears its error and changes no list; `false` = sent, and
    /// the caller re-lists as after a follow.
    pub async fn add_follow_or_queue(
        &self,
        bridge_id: String,
        id: String,
        petname: Option<String>,
        extra: Option<FfiCborValue>,
    ) -> Result<bool, FfiError> {
        let queue = crate::family::device_queue();
        self.add_follow_through(queue.as_deref(), bridge_id, id, petname, extra)
            .await
    }

    /// [`Self::remove_follow`] sent now or queued with no nest — the same
    /// contract as [`Self::add_follow_or_queue`], under the same per-account
    /// scope. `true` = queued: the account stays on the nest's list until the
    /// drain, so a caller changes no list.
    pub async fn remove_follow_or_queue(
        &self,
        bridge_id: String,
        follow_id: String,
    ) -> Result<bool, FfiError> {
        let queue = crate::family::device_queue();
        self.remove_follow_through(queue.as_deref(), bridge_id, follow_id)
            .await
    }

    /// `fauna.bridges.list_follow_requests` — the requests waiting on the
    /// account, one row per request. Ask only a bridge whose
    /// [`FfiBridgeStatus::supports_follow_requests`] is true.
    pub async fn list_follow_requests(
        &self,
        bridge_id: String,
    ) -> Result<Vec<FfiFollowRequestRow>, FfiError> {
        let reply = self
            .client()
            .list_follow_requests(bridge_id)
            .await
            .map_err(stringify)?;
        Ok(reply
            .requests
            .iter()
            .map(|r| follow_request_row(r).into())
            .collect())
    }

    /// `fauna.bridges.resolve_follow_request` with `approve: true` —
    /// idempotent; re-read the list before painting.
    pub async fn approve_follow_request(
        &self,
        bridge_id: String,
        id: String,
    ) -> Result<(), FfiError> {
        self.client()
            .approve_follow_request(bridge_id, id)
            .await
            .map_err(stringify)
    }

    /// `fauna.bridges.resolve_follow_request` with `approve: false` —
    /// idempotent; the requester may ask again.
    pub async fn refuse_follow_request(
        &self,
        bridge_id: String,
        id: String,
    ) -> Result<(), FfiError> {
        self.client()
            .refuse_follow_request(bridge_id, id)
            .await
            .map_err(stringify)
    }

    /// `fauna.bridges.feeds.list`
    pub async fn feeds_list(&self) -> Result<Vec<FfiFeedSubscription>, FfiError> {
        let reply = self.client().feeds_list().await.map_err(stringify)?;
        Ok(reply.subscriptions.into_iter().map(Into::into).collect())
    }

    /// `fauna.bridges.feeds.create` — returns the new (or existing) row id.
    pub async fn feeds_create(
        &self,
        bridge: String,
        feed_uri: String,
        name: String,
    ) -> Result<i64, FfiError> {
        self.client()
            .feeds_create(bridge, feed_uri, name)
            .await
            .map_err(stringify)
    }

    /// `fauna.bridges.feeds.delete`
    pub async fn feeds_delete(&self, id: i64) -> Result<(), FfiError> {
        self.client().feeds_delete(id).await.map_err(stringify)
    }
}

/// UniFFI face of [`fauna_client_bridges::InstalledPluginText`] — one installed
/// plugin on the admin's Bridges-page list (`bridges.md` § Hosted plugins on
/// this page), its publisher and status lines already composed in shared Rust
/// as [`LocalizedText`](fauna_core::localized::LocalizedText)s each app resolves
/// through its own i18n runtime. `principal_id_hex` is what
/// [`FfiBridgesClient::plugins_uninstall`] takes back.
///
/// Gated behind `value-format` for the SAME reason as
/// [`nostr_key_source_label`]: a bare `LocalizedText` crosses the boundary,
/// which `uniffi-bindgen-go` emits as an uncompilable cross-namespace import in
/// the Go mail-bridge's `--no-default-features` build (no Bridges page there).
#[cfg(feature = "value-format")]
#[derive(uniffi::Record, Clone, Debug, PartialEq, Eq)]
pub struct FfiInstalledPlugin {
    pub principal_id_hex: String,
    pub name: String,
    pub client_id: String,
    pub state: String,
    pub publisher: fauna_core::localized::LocalizedText,
    pub status: Vec<fauna_core::localized::LocalizedText>,
}

#[cfg(feature = "value-format")]
impl From<fauna_client_bridges::InstalledPluginText> for FfiInstalledPlugin {
    fn from(t: fauna_client_bridges::InstalledPluginText) -> Self {
        FfiInstalledPlugin {
            principal_id_hex: t.principal_id_hex,
            name: t.name,
            client_id: t.client_id,
            state: t.state,
            publisher: t.publisher,
            status: t.status,
        }
    }
}

/// UniFFI face of [`fauna_client_bridges::PluginCardText`] — one installed
/// plugin's settings card on the Bridges page, for EVERY account (`third-party.md`
/// § The principal model → *Hosted principals*): the badge and publisher
/// already composed in shared Rust, the settings as the bridge cards' own rows.
/// `principal_id_hex` is what `ConnectedAppsMachine::bind_plugin` and
/// [`FfiBridgesClient::plugins_set_setting`] take; `binding_principal_id_hex`
/// (bound only) is what `ConnectedAppsMachine::revoke_principal` takes.
///
/// Gated behind `value-format` for the reason [`FfiInstalledPlugin`] is.
#[cfg(feature = "value-format")]
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FfiPluginCard {
    pub principal_id_hex: String,
    pub name: String,
    pub client_id: String,
    pub badge: fauna_core::localized::LocalizedText,
    pub publisher: fauna_core::localized::LocalizedText,
    pub bound: bool,
    pub binding_principal_id_hex: Option<String>,
    pub settings: Vec<FfiBridgeSetting>,
}

#[cfg(feature = "value-format")]
impl TryFrom<fauna_client_bridges::PluginCardText> for FfiPluginCard {
    type Error = FfiError;

    fn try_from(t: fauna_client_bridges::PluginCardText) -> Result<Self, FfiError> {
        Ok(FfiPluginCard {
            principal_id_hex: t.principal_id_hex,
            name: t.name,
            client_id: t.client_id,
            badge: t.badge,
            publisher: t.publisher,
            bound: t.bound,
            binding_principal_id_hex: t.binding_principal_id_hex,
            settings: t
                .settings
                .into_iter()
                .map(FfiBridgeSetting::try_from)
                .collect::<Result<_, _>>()?,
        })
    }
}

/// The account's half of the hosted plugins (`fauna.plugins.{available,
/// set_settings}`) — the settings cards on the Bridges page. Each card is
/// composed once by the shared `fauna_client_bridges::plugin_card`; *Connect*
/// and *Disconnect* are the connected-apps machine's `bind_plugin` and
/// `revoke_principal`.
#[cfg(feature = "value-format")]
#[fauna_uniffi_async::export]
impl FfiBridgesClient {
    /// `fauna.plugins.available` — every installed plugin as this account's
    /// settings card, oldest install first.
    pub async fn plugins_available(&self) -> Result<Vec<FfiPluginCard>, FfiError> {
        fauna_client_bridges::PluginsClient::new(Arc::clone(&self.nest))
            .available()
            .await
            .map_err(stringify)?
            .into_iter()
            .map(|p| {
                FfiPluginCard::try_from(fauna_client_bridges::plugin_card_text(
                    fauna_client_bridges::plugin_card(p),
                ))
            })
            .collect()
    }

    /// `fauna.plugins.set_settings` — set one of this account's own settings
    /// for a plugin it has bound. `principal_id_hex` is
    /// [`FfiPluginCard::principal_id_hex`].
    pub async fn plugins_set_setting(
        &self,
        principal_id_hex: String,
        key: String,
        value: FfiCborValue,
    ) -> Result<(), FfiError> {
        let principal_id = fauna_client_bridges::principal_id_from_hex(&principal_id_hex)
            .ok_or_else(|| FfiError::General {
                msg: "not a plugin id".into(),
            })?;
        fauna_client_bridges::PluginsClient::new(Arc::clone(&self.nest))
            .set_settings(
                principal_id,
                std::collections::BTreeMap::from([(key, value.into())]),
            )
            .await
            .map(|_| ())
            .map_err(stringify)
    }
}

/// The admin's half of the hosted plugins (`fauna.plugins.{list,install,
/// uninstall}`) — the installed-plugins list and install entry on the Bridges
/// page. Each row is composed once by the shared
/// `fauna_client_bridges::installed_plugin_row` / `installed_plugin_text`.
#[cfg(feature = "value-format")]
#[fauna_uniffi_async::export]
impl FfiBridgesClient {
    /// `fauna.plugins.list` — ADMIN: every installed plugin with its runner's
    /// state, oldest install first.
    pub async fn plugins_list(&self) -> Result<Vec<FfiInstalledPlugin>, FfiError> {
        let listed = fauna_client_bridges::PluginsClient::new(Arc::clone(&self.nest))
            .list()
            .await
            .map_err(stringify)?;
        Ok(listed
            .into_iter()
            .map(fauna_client_bridges::installed_plugin_row)
            .map(|row| fauna_client_bridges::installed_plugin_text(&row).into())
            .collect())
    }

    /// `fauna.plugins.install` — ADMIN: the nest resolves and verifies the
    /// plugin's document and opens the install card in Connected apps →
    /// Requests, which the admin answers like any card.
    pub async fn plugins_install(&self, document_url: String) -> Result<(), FfiError> {
        fauna_client_bridges::PluginsClient::new(Arc::clone(&self.nest))
            .install(document_url)
            .await
            .map(|_| ())
            .map_err(stringify)
    }

    /// `fauna.plugins.uninstall` — ADMIN: every user's binding ends and the
    /// plugin's runner stops. `principal_id_hex` is
    /// [`FfiInstalledPlugin::principal_id_hex`].
    pub async fn plugins_uninstall(&self, principal_id_hex: String) -> Result<(), FfiError> {
        let principal_id = fauna_client_bridges::principal_id_from_hex(&principal_id_hex)
            .ok_or_else(|| FfiError::General {
                msg: "not a plugin id".into(),
            })?;
        fauna_client_bridges::PluginsClient::new(Arc::clone(&self.nest))
            .uninstall(principal_id)
            .await
            .map(|_| ())
            .map_err(stringify)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fauna_client::Value;
    use fauna_client_bridges::bridges_ui::BridgeSettingOption as ProtoOpt;
    use std::collections::BTreeMap;

    #[test]
    fn bridge_status_with_cbor_setting_maps() {
        let proto = BridgeStatus {
            id: "bluesky".into(),
            name: "Bluesky".into(),
            available: true,
            linked: true,
            identity: Some(BridgeIdentity {
                label: "Handle".into(),
                value: "did:plc:abc".into(),
                display: "alice.bsky.social".into(),
                extra: Default::default(),
            }),
            mode: Some("personal".into()),
            settings: vec![BridgeSetting {
                key: "write_through".into(),
                label: "Crosspost".into(),
                setting_type: "enum".into(),
                value: Value::Integer(1),
                options: Some(vec![
                    ProtoOpt {
                        value: Value::Integer(0),
                        label: "Off".into(),
                        extra: Default::default(),
                    },
                    ProtoOpt {
                        value: Value::Integer(1),
                        label: "On".into(),
                        extra: Default::default(),
                    },
                ]),
                extra: Default::default(),
            }],
            supports_follows: true,
            supports_follow_requests: true,
            link_modes: None,
            glyph: None,
            error: None,
            extra: Default::default(),
        };
        let ffi = FfiBridgeStatus::try_from(proto).unwrap();
        assert!(ffi.supports_follow_requests);
        assert_eq!(ffi.id, "bluesky");
        assert_eq!(ffi.settings.len(), 1);
        assert_eq!(ffi.settings[0].value, FfiCborValue::Integer { v: 1 });
        assert_eq!(ffi.settings[0].options.as_ref().unwrap().len(), 2);
    }

    #[test]
    fn follow_display_prefers_a_non_blank_petname_over_the_raw_id() {
        assert_eq!(
            follow_display("did:plc:abc".into(), Some("Alice".into())),
            "Alice"
        );
        assert_eq!(follow_display("did:plc:abc".into(), None), "did:plc:abc");
        // A whitespace-only petname is treated as unset, not as a blank label
        // — the exact edge case Android's hand-rolled `petname ?: id` missed.
        assert_eq!(
            follow_display("did:plc:abc".into(), Some("   ".into())),
            "did:plc:abc"
        );
    }

    #[test]
    fn a_follow_request_row_carries_the_shared_display_line_and_the_answer_id() {
        let row: FfiFollowRequestRow = FollowRequestRow {
            id: "https://remote.example/users/bob".into(),
            address: "@bob@remote.example".into(),
            name: Some("Bob".into()),
        }
        .into();
        assert_eq!(row.display, "Bob (@bob@remote.example)");
        assert_eq!(row.id, "https://remote.example/users/bob");
    }

    #[test]
    fn follow_with_extra_maps() {
        let proto = BridgeFollow {
            id: "did:plc:abc".into(),
            petname: Some("Alice".into()),
            created_at: Some(1_700_000_000),
            extra: Some(Value::Map(BTreeMap::from([(
                "handle".to_string(),
                Value::String("alice.bsky.social".into()),
            )]))),
            unknown_keys: Default::default(),
        };
        let ffi = FfiBridgeFollow::try_from(proto).unwrap();
        assert_eq!(ffi.id, "did:plc:abc");
        assert!(matches!(ffi.extra, Some(FfiCborValue::Map { .. })));
    }

    #[test]
    fn link_reply_maps() {
        let proto = LinkReply {
            linked: false,
            identity: None,
            redirect_url: Some("https://bsky.social/oauth".into()),
            extra: Default::default(),
        };
        let ffi: FfiLinkReply = proto.into();
        assert!(!ffi.linked);
        assert_eq!(
            ffi.redirect_url.as_deref(),
            Some("https://bsky.social/oauth")
        );
    }

    #[test]
    fn safe_redirect_only_https() {
        let r = |u: Option<&str>| FfiLinkReply {
            linked: false,
            identity: None,
            redirect_url: u.map(Into::into),
        };
        assert_eq!(
            link_reply_safe_redirect_url(r(Some("https://a.example/x"))).as_deref(),
            Some("https://a.example/x")
        );
        assert_eq!(
            link_reply_safe_redirect_url(r(Some("http://a.example"))),
            None
        );
        assert_eq!(link_reply_safe_redirect_url(r(Some("javascript:1"))), None);
        assert_eq!(link_reply_safe_redirect_url(r(None)), None);
    }

    #[test]
    fn link_params_compose_outbound() {
        // The shape the Kotlin/Swift dialog builds for `link`.
        let params = FfiCborValue::Map {
            entries: vec![crate::cbor::FfiCborEntry {
                key: "handle".into(),
                value: FfiCborValue::Text {
                    v: "alice.bsky.social".into(),
                },
            }],
        };
        let cbor: Value = params.into();
        assert!(matches!(cbor, Value::Map(_)));
    }
}

#[cfg(test)]
mod offline_composer_tests {
    use super::*;
    use fauna_client_testkit::RecordingQueue;

    type Pair = (Result<bool, FfiError>, Result<bool, FfiError>);

    fn follow_then_unfollow(queue: &RecordingQueue) -> Pair {
        let c = FfiBridgesClient::from_nest(NestClient::new(
            "http://127.0.0.1:9".to_string(),
            fauna_core::identity::ActorKeypair::from_secret([9u8; 32]),
        ));
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let added = c
                    .add_follow_through(
                        Some(queue),
                        "nostr".into(),
                        "npub1alice".into(),
                        None,
                        None,
                    )
                    .await;
                let removed = c
                    .remove_follow_through(Some(queue), "nostr".into(), "npub1alice".into())
                    .await;
                (added, removed)
            })
    }

    /// With no nest both doors answer QUEUED and rest in the outbox under the
    /// followed account's scope, in order.
    #[test]
    fn a_follow_and_unfollow_with_no_nest_are_queued() {
        let queue = RecordingQueue::new("disconnected");
        let (added, removed) = follow_then_unfollow(&queue);
        assert!(added.unwrap(), "no nest: the follow queued");
        assert!(removed.unwrap(), "no nest: the unfollow queued");
        let queued = queue.queued();
        let kinds: Vec<_> = queued.iter().map(|q| q.0).collect();
        assert_eq!(
            kinds,
            vec!["fauna.bridges.add_follow", "fauna.bridges.remove_follow"]
        );
        assert!(
            queued
                .iter()
                .all(|q| q.1 == "bridges.follow:nostr:npub1alice")
        );
    }

    /// Connected, both are sent (to this dummy nest they fail on the
    /// transport) and nothing is queued.
    #[test]
    fn a_follow_with_the_nest_connected_is_sent_not_queued() {
        let queue = RecordingQueue::new("connected");
        let (added, removed) = follow_then_unfollow(&queue);
        assert!(added.is_err(), "the follow was sent");
        assert!(removed.is_err(), "the unfollow was sent");
        assert!(queue.queued().is_empty());
    }
}

#[cfg(all(test, feature = "value-format"))]
mod link_possibility_face_tests {
    use super::*;
    use fauna_core::possibility::Possibility;

    #[test]
    fn link_is_blocked_by_the_same_reason_the_block_names() {
        assert_eq!(
            bridge_link_possibility(true, None, 0),
            Possibility::Possible
        );
        assert_eq!(
            bridge_link_possibility(false, None, 1),
            Possibility::Possible
        );
        let no_mode = bridge_link_possibility(false, None, 0);
        assert_eq!(
            no_mode.reason().map(|r| r.key.as_str()),
            Some("bridges.no_link_method")
        );
        let provider = bridge_link_possibility(false, Some("quota spent".into()), 0);
        assert_eq!(
            provider.reason().map(|r| r.key.as_str()),
            Some("bridges.link_blocked_by_provider")
        );
    }
}
