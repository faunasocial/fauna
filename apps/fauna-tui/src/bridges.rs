//! The unified feed-side **Bridges** page (`behavior/bridges.md`).
//!
//! **The multi-bridge twin of [`crate::nostr`].** Nostr and Bluesky each own a
//! *dedicated* page (`ui/nostr.md` / `ui/atproto.md`) because they are deep
//! integrations; this page is for the *other* feed-side bridge types — today
//! ActivityPub, tomorrow any new feed protocol — rendered from server-declared
//! metadata, one card per bridge, served identically to all 7 apps from the
//! shared `libs/fauna-client-bridges` (`bridges.md` § Layout & flow). So where
//! `nostr.rs` keys every call to `bridge_id:"nostr"`, this module iterates
//! whatever `fauna.bridges.list` returns, minus the two dedicated-page bridges.
//!
//! **The one exclusion rule is shared, never hand-rolled**
//! ([`fauna_client_bridges::is_unified_bridges_page_bridge`]): the list drops
//! `"nostr"` and `"bluesky"` so their cards never double up against their own
//! pages. `list()` itself stays unfiltered (each dedicated page needs its
//! row), and — since `refresh` below stores the whole unfiltered reply into
//! `BridgesState.bridges` — this page applies the exclusion itself, at RENDER
//! time (`elements`), the same shape web/linux/android apply
//! (`bridges.md` § Scope; `ui/atproto.md` § Migration). [`embed_bridge_card`]
//! is the other consumer of that same unfiltered snapshot: the AT Protocol page's
//! Linked-account panel embeds this module's own `bridge-card` rendering for
//! just the `"bluesky"` row (`ui/atproto.md` § Layout & flow) — one
//! `fauna.bridges.list` fetch, shared by reference, so the two pages can never
//! disagree about a bridge's status.
//!
//! **Where the logic lives.** All of it is already shared: the typed
//! `fauna_client_bridges::BridgesClient` over the unified `fauna.bridges.*`
//! wire, reached here through direct Rust with no FFI hop — the same way linux
//! consumes it (priority #2, the second direct-Rust client). This page composes
//! **zero** provider logic of its own: it renders `BridgeStatus` metadata and
//! posts `fauna.bridges.*` mutations.
//!
//! **Inline, not drill-down.** tui renders every bridge's controls at once
//! (the web/apple shape), not linux's list→detail `NavigationSplitView`: a
//! terminal has no split pane to reveal, and the cross-app action layer
//! drives every non-linux app this way already (`actions/bridges.py` —
//! `_open_bridge` is a no-op off linux). Each bridge's member elements register
//! `.within(ids::BRIDGE_CARD, i)` so a scoped `count("bridge-follow-item",
//! scope="bridge-card[0]")` reads exactly that bridge (the A6 nesting lesson —
//! a nested indexed list that skips the containment declaration silently reads
//! empty; `sync-agent.md:222`). The shared `bridge-action-button` stays the
//! same id for Link and Unlink (`bridges.md` § User actions), so — as on every
//! app — there is no client-side "is it linked" signal, and the e2e verifies
//! the outcome against `fauna.bridges.list` (`test_bridges.py`).
//!
//! **Settings rows are keyed by the setting, not its position** —
//! `bridge-setting[<key>]` (the `settings-nav-row[<key>]` idiom; ui.yaml
//! `elements.bridge-setting`, user-approved 2026-10-16), whatever control the
//! setting's type paints; the follow-add fields are `bridge-follow-id-input` /
//! `bridge-follow-petname-input` and the linked identity line `bridge-identity`.
//!
//! **Settings auto-save (`bridges.md` § Bridge settings).** A toggle and a
//! select are discrete gestures, so each commits its `set_settings` the moment
//! it fires — the tui analogue of the GUI's debounced auto-save, and non-
//! optimistic like the rest of the page: the refresh that follows a mutation is
//! what repaints, so a switch always reflects what the nest persisted.
//!
//! The async split is the page-module contract's (`apps/tui.md` § The
//! page-module contract): [`apply_local`] lands the synchronous half and hands
//! back an [`Op`]; the agent's click path awaits the op and folds its
//! [`Outcome`] before replying, while the keyboard path spawns it. There is no
//! shared *manager* behind this page (`BridgesClient` is a typed transport
//! wrapper, not a snapshot owner), so errors are written straight to
//! `App::errors` like the contacts/nostr pages — no `sync_page_error` bridge is
//! owed.

use fauna_ui_ids as ids;
use std::collections::BTreeMap;
use std::sync::Arc;

use fauna_client::NestClient;
use fauna_client_bridges::{
    BridgesClient, FollowRequestRow, InstalledPluginRow, PluginCard, PluginCardAction,
    PluginsClient, SettingControl, bridge_card_title, follow_display, follow_request_row,
    installed_plugin_row, is_unified_bridges_page_bridge, plugin_card, plugin_publisher_text,
    plugin_status_lines, setting_control,
};
use fauna_i18n::strings::{bridges as t, common};
use fauna_protocol::Value as WireValue;
use fauna_protocol::bridges_ui::{BridgeFollow, BridgeSetting, BridgeStatus};
use fauna_protocol::offline_intent::{ComposeError, Composed, OfflineIntentQueue};

use crate::app::App;
use crate::element::{Element, Field, Gesture, SelectTarget};
use crate::pages::Page;

// ── State ────────────────────────────────────────────────────────────────────

/// The Bridges page's state, hung off [`App`]. Mirrors the *bridge* statuses
/// (`bridges.md` § State & data shape — the page renders `BridgeStatus`
/// metadata) rather than inventing a page-local model.
#[derive(Default)]
pub struct BridgesState {
    /// The live WS-RPC channel, installed at the post-auth hook. `None` pre-auth
    /// — every reader degrades gracefully.
    pub nest: Option<Arc<NestClient>>,
    /// The app-wide bridge rows from the LAST unfiltered `fauna.bridges.list`
    /// fetch — every provider, including `"nostr"`/`"bluesky"`. The unified
    /// Bridges page's own [`elements`] applies
    /// [`is_unified_bridges_page_bridge`] itself at render time; a dedicated
    /// page ([`embed_bridge_card`]) reads a specific bridge straight out of
    /// this same list, so the two can never disagree about its status.
    pub bridges: Vec<BridgeStatus>,
    /// `fauna.bridges.list_follows` rows per `bridge_id`, fetched only for a
    /// linked follows-capable bridge (an unlinked one has nothing to list, and
    /// asking would turn a correct refusal into a page error).
    pub follows: BTreeMap<String, Vec<BridgeFollow>>,
    /// `fauna.bridges.list_follow_requests` rows per `bridge_id`, fetched only
    /// for a linked bridge declaring `supports_follow_requests` (`bridges.md`
    /// § Follow requests) — the card's list renders from this and nothing else.
    pub follow_requests: BTreeMap<String, Vec<FollowRequestRow>>,
    /// Per-`(bridge_id, field_key)` link-form input buffers — the metadata-
    /// driven `bridge-link-field-{key}` inputs. Keyed by both because two
    /// unlinked bridges can each declare a field of the same key.
    pub link_fields: BTreeMap<(String, String), String>,
    /// Per-`bridge_id` "ID to follow" add-form buffer.
    pub follow_id_input: BTreeMap<String, String>,
    /// Per-`bridge_id` "Petname (optional)" add-form buffer.
    pub follow_petname_input: BTreeMap<String, String>,
    /// Per-`(owner, setting_key)` buffer for a `number`- or `string`-typed
    /// [`BridgeSetting`] (the search-policy cap, a plugin's text setting).
    /// Absent means "no local edit" — [`BridgesState::setting_field`] then
    /// falls back to the live nest value, unlike [`Self::link_field`] which
    /// has no live value to fall back to.
    pub setting_inputs: BTreeMap<(SettingOwner, String), String>,
    /// The `(bridge_id, operation, target)` triples this session saw refused by
    /// the guardian gate (`family-safety.md` § Feed-source approvals). Purely
    /// the *local* half of the ask surface: it is what turns a refusal the user
    /// just hit into a visible `bridge-source-request-button`.
    ///
    /// The DURABLE half is `FamilyState::own_feed_requests`, off
    /// `fauna.family.status` — that is what survives navigation and restart, and
    /// what makes the state honest on a fresh session where this page never saw
    /// the refusal. Render reads the durable one first, this second, exactly as
    /// the contacts page orders its two (`contacts.rs`: "the durable list is
    /// what survives navigation and a restart").
    pub guardian_refused: std::collections::BTreeSet<(String, String, String)>,
    /// The admin's installed plugins (`fauna.plugins.list`, each row composed
    /// by the shared [`installed_plugin_row`]) — `None` until an admin's
    /// visit has read them, so the list paints neither rows nor its empty
    /// line before then (`bridges.md` § Hosted plugins on this page).
    pub plugins: Option<Vec<InstalledPluginRow>>,
    /// The `bridge-plugin-install-url` draft.
    pub plugin_install_url: String,
    /// An install card was opened by this visit's Install — the page points
    /// the admin at Connected apps, where the card is answered.
    pub plugin_install_opened: bool,
    /// The plugin whose inline uninstall confirm is open, by install row id.
    pub plugin_uninstall_armed: Option<Vec<u8>>,
    /// This account's settings card for every installed plugin
    /// (`fauna.plugins.available`, each composed by the shared
    /// [`plugin_card`]) — one more `bridge-card` each, after the bridges.
    pub plugin_cards: Vec<PluginCard>,
    /// A bind card was opened by this visit's Connect — the page points the
    /// user at Connected apps, where the card is answered.
    pub plugin_bind_opened: bool,
    /// Bumped by every [`Outcome::Loaded`] this page's own ops fold (a follow,
    /// an unfollow, a link, a visit); the AT Protocol push resync carries it,
    /// so a late one never repaints the follows a newer gesture folded
    /// ([`apply_resync`], the late-fold rule's generation half).
    pub(crate) gesture_gen: crate::settings::GestureGen,
}

/// Whose settings a settings row edits: a bridge's
/// (`fauna.bridges.set_settings`) or, for this account, an installed
/// plugin's (`fauna.plugins.set_settings`, by install row id). One renderer
/// serves both — a plugin's settings are the same `BridgeSetting` vocabulary
/// (`third-party.md` § The manifest).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SettingOwner {
    Bridge(String),
    Plugin(Vec<u8>),
}

impl BridgesState {
    /// The declared modes that apply on tui — the shared platform filter
    /// (`fauna_client_bridges::applicable_modes`, lifted 2026-08-15). tui had
    /// NO filter before this: a `platform`-scoped mode (Nostr's `"web"`
    /// NIP-07) counted toward `link_block`'s applicable count and could become
    /// [`Self::primary_mode`], rendering a form whose `client_action` (a
    /// browser extension) this app cannot perform — the live-but-inert control
    /// the link-block rule exists to prevent.
    fn platform_modes(bridge: &BridgeStatus) -> Vec<fauna_protocol::bridges_ui::BridgeLinkMode> {
        bridge
            .link_modes
            .as_deref()
            .map(|m| fauna_client_bridges::applicable_modes(m, "tui"))
            .unwrap_or_default()
    }

    /// The link *request* mode for an unlinked bridge — its single applicable
    /// mode. Every currently-live feed-side provider has exactly one
    /// (`actions/bridges.py` — "assumes a single applicable mode"); a
    /// multi-mode picker is unbuilt and unexercised (`bridges.md` § Link modes
    /// flags it an open unknown).
    fn primary_mode(bridge: &BridgeStatus) -> Option<fauna_protocol::bridges_ui::BridgeLinkMode> {
        Self::platform_modes(bridge).into_iter().next()
    }

    fn link_field(&self, bridge_id: &str, key: &str) -> String {
        self.link_fields
            .get(&(bridge_id.to_string(), key.to_string()))
            .cloned()
            .unwrap_or_default()
    }

    /// The live setting `key` of `owner`, as the last read returned it.
    fn live_setting(&self, owner: &SettingOwner, key: &str) -> Option<&BridgeSetting> {
        let settings = match owner {
            SettingOwner::Bridge(id) => &self.bridges.iter().find(|b| &b.id == id)?.settings,
            SettingOwner::Plugin(id) => {
                &self
                    .plugin_cards
                    .iter()
                    .find(|c| &c.principal_id == id)?
                    .settings
            }
        };
        settings.iter().find(|s| s.key == key)
    }

    /// The displayed/edited text for a `number` or `string` setting: the
    /// local buffer if the user has started editing, else the live nest
    /// value stringified — so both the paint and the FIRST keystroke
    /// (`crate::element::Field`'s generic read) start from what is actually
    /// persisted rather than blanking a populated value.
    fn setting_field(&self, owner: &SettingOwner, key: &str) -> String {
        if let Some(v) = self.setting_inputs.get(&(owner.clone(), key.to_string())) {
            return v.clone();
        }
        match self.live_setting(owner, key) {
            Some(s) if setting_control(&s.setting_type) == SettingControl::Number => {
                setting_number(s).to_string()
            }
            Some(s) => setting_str(s),
            None => String::new(),
        }
    }
}

/// Build the page state at the post-auth hook. Deliberately does **not** kick a
/// fetch: entering the tab is the trigger ([`nav_enter_op`], awaited on the nav
/// edge), so a login never pays for a page the user may not open — the same
/// posture Nostr/Media take.
pub fn init(nest: Arc<NestClient>) -> BridgesState {
    BridgesState {
        nest: Some(nest),
        ..BridgesState::default()
    }
}

/// The refetch entering this tab implies — the page's leg of the one nav-edge
/// hook (`crate::app::on_nav_enter`). Returns the op; the caller runs it (the
/// agent awaits, the keyboard spawns), never a fire-and-forget spawn that could
/// race a same-visit mutation.
pub fn nav_enter_op(state: &BridgesState, admin: bool) -> Option<Op> {
    Some(Op::Refresh {
        nest: state.nest.clone()?,
        admin,
    })
}

/// Re-read the bridge list off a *push* or a reconnect rather than a visit —
/// `fauna_protocol::StaleSurfaces::bridges`: a link or an unlink committed on
/// the nest, from an OAuth callback (the person finished in their browser) or
/// on another device (`bridges.md` § Linking a Bluesky account (OAuth) → *A
/// committed link change is pushed*).
///
/// The nav edge's own read, deliberately not page-gated: the AT Protocol and
/// Nostr pages paint their link panels from this same state, and a link moves
/// once per gesture. It carries [`BridgesState::gesture_gen`] as it is built,
/// because it lands whenever the channel is drained and must not repaint a
/// follow or unfollow that folded meanwhile ([`apply_resync`]). `None` before
/// login (no nest), which is also when there is nothing a push could be about.
pub fn resync_op(state: &BridgesState, admin: bool) -> Option<Op> {
    Some(Op::Resync {
        nest: state.nest.clone()?,
        admin,
        resync_of: state.gesture_gen,
    })
}

// ── Field access ─────────────────────────────────────────────────────────────

/// A Bridges-page editable field. Every one is a local buffer committed by an
/// explicit button (add-follow) or an [`crate::element::Role::InputCommit`]
/// activation (the `number` setting), never per keystroke. The follow buffers
/// render as `bridge-follow-id-input` / `bridge-follow-petname-input`, a
/// setting's as `bridge-setting[<key>]` (module docs).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BridgesField {
    /// A `bridge-link-field-{key}` input, keyed by the bridge and the provider-
    /// declared field key.
    LinkField { bridge_id: String, key: String },
    /// The per-bridge "ID to follow" add-form buffer.
    FollowId { bridge_id: String },
    /// The per-bridge "Petname (optional)" add-form buffer.
    FollowPetname { bridge_id: String },
    /// A `number`- or `string`-typed [`BridgeSetting`] buffer, keyed by its
    /// owner and the setting's key (the search-policy cap, a plugin's text
    /// setting — `bridges.md` § Bridge settings). Committed by
    /// [`Action::CommitSetting`].
    Setting { owner: SettingOwner, key: String },
    /// The admin's `bridge-plugin-install-url` draft, committed by
    /// [`Action::InstallPlugin`].
    PluginInstallUrl,
}

pub fn field(state: &BridgesState, field: &BridgesField) -> String {
    match field {
        BridgesField::LinkField { bridge_id, key } => state.link_field(bridge_id, key),
        BridgesField::FollowId { bridge_id } => state
            .follow_id_input
            .get(bridge_id)
            .cloned()
            .unwrap_or_default(),
        BridgesField::FollowPetname { bridge_id } => state
            .follow_petname_input
            .get(bridge_id)
            .cloned()
            .unwrap_or_default(),
        BridgesField::Setting { owner, key } => state.setting_field(owner, key),
        BridgesField::PluginInstallUrl => state.plugin_install_url.clone(),
    }
}

pub fn set_field(state: &mut BridgesState, field: BridgesField, value: String) {
    match field {
        BridgesField::LinkField { bridge_id, key } => {
            state.link_fields.insert((bridge_id, key), value);
        }
        BridgesField::FollowId { bridge_id } => {
            state.follow_id_input.insert(bridge_id, value);
        }
        BridgesField::FollowPetname { bridge_id } => {
            state.follow_petname_input.insert(bridge_id, value);
        }
        BridgesField::Setting { owner, key } => {
            state.setting_inputs.insert((owner, key), value);
        }
        BridgesField::PluginInstallUrl => state.plugin_install_url = value,
    }
}

// ── Gestures ─────────────────────────────────────────────────────────────────

/// A gesture on the Bridges page. Each maps onto one `fauna.bridges.*` call or a
/// local buffer change — never a navigation decision of its own.
#[derive(Debug, Clone)]
pub enum Action {
    /// `bridge-action-button` (unlinked) — `fauna.bridges.link` in the bridge's
    /// single mode, then refresh. Params come from the mode's declared
    /// `bridge-link-field-{key}` buffers.
    Link { bridge_id: String, mode: String },
    /// `bridge-action-button` (linked) — `fauna.bridges.unlink`, then refresh.
    Unlink { bridge_id: String },
    /// A boolean setting toggle (`bridge-setting[<key>]`) — `set_settings` with just that key.
    /// `value` is the value the tap should PRODUCE, so a click is idempotent
    /// from a driver's side (the Nostr content-flag convention).
    ToggleSetting {
        owner: SettingOwner,
        key: String,
        value: bool,
    },
    /// A `select` setting (`bridge-setting[<key>]`) — carried by index because [`SelectTarget`]
    /// must stay `Copy` and cannot hold the `String` bridge id / key; resolved
    /// back to `(bridge_id, key)` against the live snapshot in [`apply_local`]
    /// (the row-scoped-select convention, e.g. `SelectTarget::FolderConflictPolicy`).
    SetSelectSetting {
        bridge: usize,
        setting: usize,
        value: String,
    },
    /// A plugin card's `select` setting (`bridge-setting[<key>]`) — the
    /// [`Self::SetSelectSetting`] indirection over
    /// [`BridgesState::plugin_cards`].
    SetPluginSelectSetting {
        plugin: usize,
        setting: usize,
        value: String,
    },
    /// `bridge-source-request-button` — the ward's "ask your guardian" beside a
    /// `feed_sources` refusal (`family-safety.md` § Feed-source approvals).
    /// Carries the whole triple because that is what the grant is scoped to.
    RequestFeedSource {
        bridge_id: String,
        operation: String,
        target: String,
        label: String,
    },
    /// A `number` or `string` setting (`bridge-setting[<key>]`) — `set_settings` with the
    /// [`BridgesField::Setting`] buffer. A number parses via the shared
    /// [`fauna_core::format::parse_count_i64`] (non-negative only; nest-side
    /// range validation is the real guard — `content-index.md` § Bridge
    /// content in the Search corpus); a string commits as typed. Committed by
    /// [`crate::element::Role::InputCommit`] activation, the
    /// `folder-member-cap-input` idiom — this IS the tui analogue of the GUI's
    /// debounced auto-save, since a terminal has no keystroke-timer concept
    /// (module docs).
    CommitSetting { owner: SettingOwner, key: String },
    /// `bridge-add-follow-button` — `fauna.bridges.add_follow` from the per-
    /// bridge id/petname buffers, then refresh.
    AddFollow { bridge_id: String },
    /// `bridge-follow-remove` — `fauna.bridges.remove_follow`, keyed by the
    /// follow's own id (not a positional index — a list that shifted under us
    /// must still remove the row the user saw; the Nostr follow-remove rule).
    RemoveFollow { bridge_id: String, id: String },
    /// `bridge-follow-request-approve` — `fauna.bridges.resolve_follow_request`
    /// with `approve: true`, keyed by the request's own id (never a position:
    /// the list may have shifted under the click), then re-read.
    ApproveFollowRequest { bridge_id: String, id: String },
    /// `bridge-follow-request-refuse` — the same kind with `approve: false`.
    RefuseFollowRequest { bridge_id: String, id: String },
    /// `bridge-plugin-install-submit` — ADMIN: `fauna.plugins.install` with
    /// the URL draft; the nest opens the install card, answered in Connected
    /// apps like any card.
    InstallPlugin,
    /// `bridge-plugin-uninstall` — the first press arms the inline confirm,
    /// a press on the armed row runs `fauna.plugins.uninstall`. Keyed by the
    /// install row's id, never a position.
    UninstallPlugin(Vec<u8>),
    /// The confirm's Keep — closes it, nothing reaches the nest.
    CancelUninstallPlugin,
    /// A plugin card's `bridge-action-button` while unbound — *Connect*:
    /// `fauna.plugins.bind` through the connected-apps machine, which shows
    /// the bind card in Connected apps → Requests, answered there through its
    /// one approve path. Keyed by the install row's id.
    ConnectPlugin(Vec<u8>),
    /// A plugin card's `bridge-action-button` while bound — *Disconnect*:
    /// the roster's one verb on the binding row, through the same machine.
    DisconnectPlugin(Vec<u8>),
    /// `connected-apps-item-settings-link` — open this page from a plugin's
    /// roster row, where its settings card is.
    Open,
}

impl Action {
    /// The wire kind this gesture issues — the offline gate's input
    /// (`crate::element::Gesture::wire_kind`). Exhaustive with no fallback
    /// arm, so a new bridge gesture must answer the offline question.
    ///
    /// Every arm mutates, so none is `None`: the page's own doc comment above
    /// says each action "maps onto one `fauna.bridges.*` call or a local
    /// buffer change", and the local buffer changes are [`BridgesField`]
    /// writes, not gestures.
    pub fn wire_kind(&self) -> Option<&'static str> {
        Some(match self {
            Action::Link { .. } => "fauna.bridges.link",
            Action::Unlink { .. } => "fauna.bridges.unlink",
            // All three setting shapes commit through the one `set_settings`
            // call (see [`apply_local`] — select/number resolve to the same
            // `Op`).
            Action::ToggleSetting {
                owner: SettingOwner::Plugin(_),
                ..
            }
            | Action::CommitSetting {
                owner: SettingOwner::Plugin(_),
                ..
            }
            | Action::SetPluginSelectSetting { .. } => "fauna.plugins.set_settings",
            Action::ToggleSetting { .. }
            | Action::SetSelectSetting { .. }
            | Action::CommitSetting { .. } => "fauna.bridges.set_settings",
            Action::AddFollow { .. } => "fauna.bridges.add_follow",
            Action::RemoveFollow { .. } => "fauna.bridges.remove_follow",
            Action::ApproveFollowRequest { .. } | Action::RefuseFollowRequest { .. } => {
                "fauna.bridges.resolve_follow_request"
            }
            // The one gesture on this page that is NOT a `fauna.bridges.*`
            // call: the ask rides the family namespace, because it is a request
            // about policy rather than an operation on the bridge.
            Action::RequestFeedSource { .. } => "fauna.family.feed_source.request",
            Action::InstallPlugin => "fauna.plugins.install",
            Action::UninstallPlugin(_) => "fauna.plugins.uninstall",
            Action::ConnectPlugin(_) => "fauna.plugins.bind",
            Action::DisconnectPlugin(_) => "fauna.principals.revoke",
            Action::CancelUninstallPlugin | Action::Open => return None,
        })
    }
}

pub fn apply_local(app: &mut App, action: Action) -> Option<Op> {
    let st = &mut app.bridges;
    match action {
        Action::Link { bridge_id, mode } => {
            // The action asks the answer the button painted from and refuses
            // with its reason (`ui/README.md` § Offer only what is possible,
            // rule 6).
            if let Some(bridge) = st.bridges.iter().find(|b| b.id == bridge_id) {
                let answer = fauna_client_bridges::bridge_link_possibility(
                    bridge,
                    BridgesState::platform_modes(bridge).len(),
                );
                if app.errors.refuse(Page::Bridges, &answer) {
                    return None;
                }
            }
            let st = &mut app.bridges;
            let nest = st.nest.clone()?;
            // Build the mode's params from the declared field buffers. A
            // zero-field mode (ActivityPub `enable`) yields an empty map.
            let mut params = BTreeMap::new();
            if let Some(bridge) = st.bridges.iter().find(|b| b.id == bridge_id)
                && let Some(m) = BridgesState::primary_mode(bridge)
            {
                for f in &m.fields {
                    params.insert(
                        f.key.clone(),
                        WireValue::String(st.link_field(&bridge_id, &f.key).trim().to_string()),
                    );
                }
            }
            app.errors.remove(&Page::Bridges);
            Some(Op::Link {
                nest,
                bridge_id,
                mode,
                params: WireValue::Map(params),
            })
        }
        Action::Unlink { bridge_id } => Some(Op::Unlink {
            nest: st.nest.clone()?,
            bridge_id,
        }),
        Action::ToggleSetting { owner, key, value } => {
            settings_op(st.nest.clone()?, owner, key, WireValue::Bool(value))
        }
        Action::SetSelectSetting {
            bridge,
            setting,
            value,
        } => {
            let nest = st.nest.clone()?;
            // Resolve the indices against the live snapshot — the same shape the
            // row-scoped selects use. A stale index (the list changed under a
            // slow select) simply resolves to nothing and drops the gesture.
            let b = st.bridges.get(bridge)?;
            let s = b.settings.get(setting)?;
            let wire = select_wire_value(s, &value);
            Some(Op::SetSettings {
                nest,
                bridge_id: b.id.clone(),
                settings: WireValue::Map(BTreeMap::from_iter([(s.key.clone(), wire)])),
            })
        }
        Action::SetPluginSelectSetting {
            plugin,
            setting,
            value,
        } => {
            let nest = st.nest.clone()?;
            // The `SetSelectSetting` resolution, over the plugin cards.
            let card = st.plugin_cards.get(plugin)?;
            let s = card.settings.get(setting)?;
            settings_op(
                nest,
                SettingOwner::Plugin(card.principal_id.clone()),
                s.key.clone(),
                select_wire_value(s, &value),
            )
        }
        Action::CommitSetting { owner, key } => {
            let nest = st.nest.clone()?;
            // Falls back to the LIVE value (not the raw buffer) the same way
            // the paint does, so an activation with no local edit re-commits
            // the value already shown rather than silently dropping — and a
            // successful number parse always yields a wire-sendable number.
            let raw = st.setting_field(&owner, &key);
            let number = st
                .live_setting(&owner, &key)
                .is_some_and(|s| setting_control(&s.setting_type) == SettingControl::Number);
            let value = if number {
                WireValue::Integer(fauna_core::format::parse_count_i64(&raw)? as i128)
            } else {
                WireValue::String(raw)
            };
            // Clear the buffer: the repaint after `refresh` is what should own
            // the displayed text from here (the nest may have clamped a
            // number), matching the page's non-optimistic contract for the
            // other setting shapes (module docs).
            st.setting_inputs.remove(&(owner.clone(), key.clone()));
            settings_op(nest, owner, key, value)
        }
        Action::AddFollow { bridge_id } => {
            let nest = st.nest.clone()?;
            let id = st
                .follow_id_input
                .get(&bridge_id)
                .cloned()
                .unwrap_or_default()
                .trim()
                .to_string();
            // The press asks the same draft answer the button paints from and
            // refuses with its reason (rules 4 and 7) — never a silent drop.
            let answer = fauna_client_bridges::bridge_forms::bridge_follow_possibility(&id);
            if !answer.is_possible() {
                if let Some(reason) = answer.reason() {
                    app.errors
                        .insert(Page::Bridges, crate::wizard::localized(reason));
                }
                return None;
            }
            let petname = {
                let p = st
                    .follow_petname_input
                    .get(&bridge_id)
                    .cloned()
                    .unwrap_or_default();
                let p = p.trim().to_string();
                (!p.is_empty()).then_some(p)
            };
            st.follow_id_input.remove(&bridge_id);
            st.follow_petname_input.remove(&bridge_id);
            Some(Op::AddFollow {
                nest,
                queue: offline_queue(&app.account_outbox),
                bridge_id,
                id,
                petname,
            })
        }
        Action::RemoveFollow { bridge_id, id } => Some(Op::RemoveFollow {
            nest: st.nest.clone()?,
            queue: offline_queue(&app.account_outbox),
            bridge_id,
            id,
        }),
        Action::ApproveFollowRequest { bridge_id, id } => Some(Op::ResolveFollowRequest {
            nest: st.nest.clone()?,
            bridge_id,
            id,
            approve: true,
        }),
        Action::RefuseFollowRequest { bridge_id, id } => Some(Op::ResolveFollowRequest {
            nest: st.nest.clone()?,
            bridge_id,
            id,
            approve: false,
        }),
        Action::RequestFeedSource {
            bridge_id,
            operation,
            target,
            label,
        } => Some(Op::RequestFeedSource {
            nest: st.nest.clone()?,
            bridge_id,
            operation,
            target,
            label,
        }),
        Action::InstallPlugin => {
            let nest = st.nest.clone()?;
            let document_url = st.plugin_install_url.trim().to_string();
            let answer =
                fauna_client_bridges::bridge_forms::plugin_install_possibility(&document_url);
            if !answer.is_possible() {
                if let Some(reason) = answer.reason() {
                    app.errors
                        .insert(Page::Bridges, crate::wizard::localized(reason));
                }
                return None;
            }
            st.plugin_install_opened = false;
            app.errors.remove(&Page::Bridges);
            Some(Op::InstallPlugin { nest, document_url })
        }
        Action::UninstallPlugin(principal_id) => {
            if st.plugin_uninstall_armed.as_deref() != Some(principal_id.as_slice()) {
                st.plugin_uninstall_armed = Some(principal_id);
                return None;
            }
            st.plugin_uninstall_armed = None;
            Some(Op::UninstallPlugin {
                nest: st.nest.clone()?,
                principal_id,
            })
        }
        Action::CancelUninstallPlugin => {
            st.plugin_uninstall_armed = None;
            None
        }
        Action::ConnectPlugin(principal_id) => {
            st.plugin_bind_opened = false;
            app.errors.remove(&Page::Bridges);
            Some(Op::ConnectPlugin {
                machine: app.settings.connected_apps.machine.clone()?,
                principal_id,
            })
        }
        Action::DisconnectPlugin(binding_principal_id) => {
            app.errors.remove(&Page::Bridges);
            Some(Op::DisconnectPlugin {
                nest: st.nest.clone()?,
                machine: app.settings.connected_apps.machine.clone()?,
                binding_principal_id,
                admin: app.am_i_admin,
            })
        }
        Action::Open => {
            app.page = Page::Bridges;
            nav_enter_op(&app.bridges, app.am_i_admin)
        }
    }
}

/// The settings write for one row — the bridge's `fauna.bridges.set_settings`
/// or the plugin's `fauna.plugins.set_settings` — with just that key.
fn settings_op(
    nest: Arc<NestClient>,
    owner: SettingOwner,
    key: String,
    value: WireValue,
) -> Option<Op> {
    Some(match owner {
        SettingOwner::Bridge(bridge_id) => Op::SetSettings {
            nest,
            bridge_id,
            settings: WireValue::Map(BTreeMap::from_iter([(key, value)])),
        },
        SettingOwner::Plugin(principal_id) => Op::SetPluginSettings {
            nest,
            principal_id,
            settings: BTreeMap::from_iter([(key, value)]),
        },
    })
}

// ── Network half ─────────────────────────────────────────────────────────────

/// The network half of a Bridges gesture — owns only `Arc`s + owned data, so it
/// can be awaited on the agent's path or spawned on the keyboard's.
pub enum Op {
    /// `fauna.bridges.list` (+ `list_follows` per linked follows-capable
    /// bridge) — the nav edge, and after every mutation (the fresh status IS
    /// the observable effect). `admin` adds the installed-plugins read.
    Refresh { nest: Arc<NestClient>, admin: bool },
    Link {
        nest: Arc<NestClient>,
        bridge_id: String,
        mode: String,
        params: WireValue,
    },
    Unlink {
        nest: Arc<NestClient>,
        bridge_id: String,
    },
    /// [`Op::Refresh`] off a *push* or a reconnect rather than a visit or a
    /// gesture ([`resync_op`], `fauna_protocol::StaleSurfaces::bridges`) —
    /// above all the link an OAuth callback stored while the person was in
    /// their browser. `resync_of` is [`BridgesState::gesture_gen`] as the op
    /// was built, so the read folds through [`apply_resync`] and never
    /// repaints over a gesture that folded meanwhile.
    Resync {
        nest: Arc<NestClient>,
        admin: bool,
        resync_of: crate::settings::GestureGen,
    },
    SetSettings {
        nest: Arc<NestClient>,
        bridge_id: String,
        settings: WireValue,
    },
    /// `fauna.bridges.add_follow`, then re-read. `queue` is the device's
    /// outbox ([`App::account_outbox`]): with no nest the follow is queued
    /// instead of sent into a dead connection ([`Outcome::FollowQueued`]), and
    /// nothing is re-read.
    AddFollow {
        nest: Arc<NestClient>,
        queue: Option<Arc<dyn OfflineIntentQueue>>,
        bridge_id: String,
        id: String,
        petname: Option<String>,
    },
    /// `fauna.bridges.remove_follow`, then re-read — queued like
    /// [`Op::AddFollow`] when there is no nest.
    RemoveFollow {
        nest: Arc<NestClient>,
        queue: Option<Arc<dyn OfflineIntentQueue>>,
        bridge_id: String,
        id: String,
    },
    /// `fauna.bridges.resolve_follow_request` — approve or refuse one waiting
    /// follow request, then re-read (non-optimistic: the list repaints from the
    /// nest's own answer).
    ResolveFollowRequest {
        nest: Arc<NestClient>,
        bridge_id: String,
        id: String,
        approve: bool,
    },
    /// `fauna.family.feed_source.request` — the ward's "ask your guardian"
    /// beside a `feed_sources` refusal (`family-safety.md` § Feed-source
    /// approvals). Re-reads `fauna.family.status` on success so the durable ask
    /// list lands with the ack, the shape the contacts page's ask uses.
    RequestFeedSource {
        nest: Arc<NestClient>,
        bridge_id: String,
        operation: String,
        target: String,
        label: String,
    },
    /// `fauna.plugins.install` — ADMIN: opens the install card.
    InstallPlugin {
        nest: Arc<NestClient>,
        document_url: String,
    },
    /// `fauna.plugins.uninstall` — ADMIN, then re-read the list.
    UninstallPlugin {
        nest: Arc<NestClient>,
        principal_id: Vec<u8>,
    },
    /// *Connect*: the connected-apps machine's `bind_plugin`, which opens the
    /// bind card into its Requests tray.
    ConnectPlugin {
        machine: Arc<fauna_client_connected_apps::ConnectedAppsMachine>,
        principal_id: Vec<u8>,
    },
    /// *Disconnect*: the connected-apps machine's `revoke_principal` on the
    /// binding row, then re-read the page (`admin` re-reads the installed
    /// list too, whose bound-accounts count just moved).
    DisconnectPlugin {
        nest: Arc<NestClient>,
        machine: Arc<fauna_client_connected_apps::ConnectedAppsMachine>,
        binding_principal_id: Vec<u8>,
        admin: bool,
    },
    /// `fauna.plugins.set_settings` — this account's own settings for a
    /// plugin it has bound, then re-read the page.
    SetPluginSettings {
        nest: Arc<NestClient>,
        principal_id: Vec<u8>,
        settings: BTreeMap<String, WireValue>,
    },
}

/// What an op resolved to.
#[derive(Debug)]
pub enum Outcome {
    /// Fresh unified-page bridge rows + their follows. Every successful op ends
    /// here — the page is non-optimistic by construction, so a painted card
    /// always reflects what the nest actually persisted, never the tap.
    Loaded {
        bridges: Vec<BridgeStatus>,
        follows: BTreeMap<String, Vec<BridgeFollow>>,
        follow_requests: BTreeMap<String, Vec<FollowRequestRow>>,
        /// The admin's installed plugins when this read asked for them;
        /// `None` leaves the page's list as it was.
        plugins: Option<Vec<InstalledPluginRow>>,
        /// This account's plugin settings cards when this read asked for
        /// them; `None` leaves the page's cards as they were.
        plugin_cards: Option<Vec<PluginCard>>,
    },
    /// A follow or unfollow was queued — no nest; it rests in the device's
    /// outbox and drains when the nest is back. The list is left as it was:
    /// the page paints only what the nest persisted, and the nest's list after
    /// the drain is the word.
    FollowQueued,
    /// The install card is open — the admin answers it in Connected apps.
    PluginInstallOpened,
    /// The bind card is open — the user answers it in Connected apps.
    PluginBindOpened,
    /// A push or reconnect re-read ([`Op::Resync`]) landed: `read` is what it
    /// found and `resync_of` the gesture generation it was built under. Folded
    /// by [`apply_resync`].
    Resynced {
        read: Box<Outcome>,
        resync_of: crate::settings::GestureGen,
    },
    /// A transport or provider failure — lands on `error-message`.
    Failed(String),
    /// The guardian gate refused this operation (the typed
    /// `guardian_approval_required` suffix, never a string match). Carries the
    /// triple so the ask button can be offered for exactly the operation that
    /// was refused, and nothing else.
    ///
    /// The refusal ALSO lands on `error-message`: it is still a real failure,
    /// just not a dead end — clause (b) of the three rules the contacts half
    /// established (`family-safety.md` § Child-initiated contact requests →
    /// *App affordance*).
    RefusedByGuardian {
        bridge_id: String,
        operation: String,
        target: String,
    },
    /// The ask landed. Carries the nest's own re-read list so the pending state
    /// is durable within the session too, not merely across a restart; an empty
    /// list means the re-read failed, which is not a failed ask.
    FeedSourceRequested {
        requests: Vec<fauna_client_family::family::FamilyFeedRequestInfo>,
    },
    /// The ask itself failed (cap reached, knob off — typed refusals the ward
    /// reads verbatim; the guardian gate's own error would mislead here).
    FeedSourceRequestFailed(String),
}

impl Op {
    pub async fn run(self) -> Outcome {
        match self {
            Op::Refresh { nest, admin } => refresh_page(nest, admin).await,
            Op::Link {
                nest,
                bridge_id,
                mode,
                params,
            } => {
                let client = BridgesClient::new(Arc::clone(&nest));
                match client.link(bridge_id.clone(), mode, params).await {
                    // An OAuth mode (Bluesky) does not link here: its reply
                    // names the provider's authorize page, which the person
                    // finishes in their browser — the same leg linux's
                    // `OpenUrl` and web's `window.location.href` take. Only an
                    // `https://` page is opened (`LinkReply::safe_redirect_url`).
                    // The bridge reads linked once the nest's callback lands,
                    // and the nest says so: `fauna.bridges.push.link_changed`
                    // stales the bridge list and [`resync_op`] re-reads it.
                    Ok(reply) => {
                        if let Some(url) = reply.safe_redirect_url() {
                            crate::os_open::open(url);
                        }
                        refresh(nest).await
                    }
                    // A `Link` ask carries an EMPTY target by construction —
                    // approving a link approves connecting that bridge, and the
                    // OAuth mode is mechanism, not scope
                    // (`FeedSourceOperation::takes_target`).
                    Err(e) => guardian_gate_or_failed(
                        e,
                        bridge_id,
                        fauna_core::data::FeedSourceOperation::Link,
                        String::new(),
                    ),
                }
            }
            Op::Resync {
                nest,
                admin,
                resync_of,
            } => Outcome::Resynced {
                read: Box::new(refresh_page(nest, admin).await),
                resync_of,
            },
            Op::Unlink { nest, bridge_id } => {
                let client = BridgesClient::new(Arc::clone(&nest));
                match client.unlink(bridge_id).await {
                    Ok(()) => refresh(nest).await,
                    Err(e) => Outcome::Failed(e.to_string()),
                }
            }
            Op::SetSettings {
                nest,
                bridge_id,
                settings,
            } => {
                let client = BridgesClient::new(Arc::clone(&nest));
                match client.set_settings(bridge_id, settings).await {
                    Ok(()) => refresh(nest).await,
                    Err(e) => Outcome::Failed(e.to_string()),
                }
            }
            Op::AddFollow {
                nest,
                queue,
                bridge_id,
                id,
                petname,
            } => {
                let client = BridgesClient::new(Arc::clone(&nest));
                match client
                    .add_follow_or_queue(
                        queue.as_deref(),
                        bridge_id.clone(),
                        id.clone(),
                        petname,
                        None,
                    )
                    .await
                {
                    Ok(Composed::Queued(_)) => Outcome::FollowQueued,
                    Ok(Composed::Sent(())) => refresh(nest).await,
                    Err(ComposeError::Rpc(e)) => guardian_gate_or_failed(
                        e,
                        bridge_id,
                        fauna_core::data::FeedSourceOperation::Follow,
                        id,
                    ),
                    Err(e @ ComposeError::Queue(_)) => Outcome::Failed(e.to_string()),
                }
            }
            Op::RemoveFollow {
                nest,
                queue,
                bridge_id,
                id,
            } => {
                let client = BridgesClient::new(Arc::clone(&nest));
                match client
                    .remove_follow_or_queue(queue.as_deref(), bridge_id, id)
                    .await
                {
                    Ok(Composed::Queued(_)) => Outcome::FollowQueued,
                    Ok(Composed::Sent(())) => refresh(nest).await,
                    Err(e) => Outcome::Failed(e.to_string()),
                }
            }
            Op::ResolveFollowRequest {
                nest,
                bridge_id,
                id,
                approve,
            } => {
                let client = BridgesClient::new(Arc::clone(&nest));
                let resolved = if approve {
                    client.approve_follow_request(bridge_id, id).await
                } else {
                    client.refuse_follow_request(bridge_id, id).await
                };
                match resolved {
                    Ok(()) => refresh(nest).await,
                    Err(e) => Outcome::Failed(e.to_string()),
                }
            }
            Op::RequestFeedSource {
                nest,
                bridge_id,
                operation,
                target,
                label,
            } => {
                let client = fauna_client_family::FamilyClient::new(Arc::clone(&nest));
                match client
                    .feed_source_request(bridge_id, operation, target, label)
                    .await
                {
                    // Re-read so the pending state is the nest's own view, not
                    // ours. A failed re-read is not a failed ask — the guardian
                    // has been rung — so it degrades to an empty list and the
                    // local refusal set carries the render.
                    Ok(()) => Outcome::FeedSourceRequested {
                        requests: client
                            .status()
                            .await
                            .map(|s| s.feed_requests)
                            .unwrap_or_default(),
                    },
                    Err(e) => Outcome::FeedSourceRequestFailed(e.to_string()),
                }
            }
            Op::InstallPlugin { nest, document_url } => {
                match PluginsClient::new(nest).install(document_url).await {
                    Ok(_) => Outcome::PluginInstallOpened,
                    Err(e) => Outcome::Failed(e.to_string()),
                }
            }
            Op::UninstallPlugin { nest, principal_id } => {
                match PluginsClient::new(Arc::clone(&nest))
                    .uninstall(principal_id)
                    .await
                {
                    Ok(_) => refresh_page(nest, true).await,
                    Err(e) => Outcome::Failed(e.to_string()),
                }
            }
            Op::ConnectPlugin {
                machine,
                principal_id,
            } => {
                machine.bind_plugin(principal_id).await;
                match machine_error(&machine) {
                    Some(e) => Outcome::Failed(e),
                    None => Outcome::PluginBindOpened,
                }
            }
            Op::DisconnectPlugin {
                nest,
                machine,
                binding_principal_id,
                admin,
            } => {
                machine.revoke_principal(binding_principal_id).await;
                match machine_error(&machine) {
                    Some(e) => Outcome::Failed(e),
                    None => refresh_page(nest, admin).await,
                }
            }
            Op::SetPluginSettings {
                nest,
                principal_id,
                settings,
            } => {
                match PluginsClient::new(Arc::clone(&nest))
                    .set_settings(principal_id, settings)
                    .await
                {
                    Ok(_) => refresh_page(nest, false).await,
                    Err(e) => Outcome::Failed(e.to_string()),
                }
            }
        }
    }
}

/// The connected-apps machine's error after a gesture, resolved — it carries
/// the page error a Connect or Disconnect failed with.
fn machine_error(machine: &fauna_client_connected_apps::ConnectedAppsMachine) -> Option<String> {
    machine
        .snapshot()
        .error
        .map(|e| e.resolve(fauna_i18n::strings::lookup))
}

/// Split the guardian gate off every other failure, on the SHARED typed
/// predicate rather than a per-app string match — the namespace naming *which*
/// handler refused is the nest's business, not this page's
/// (`RpcError::is_guardian_approval_required`; the contacts page's knock send
/// does the same for the same reason).
///
/// Offering the ask only on the *typed* refusal is rule (a) of the three the
/// contacts half established: painting it on a transport failure would tell an
/// unsupervised user their account is supervised.
fn guardian_gate_or_failed(
    e: fauna_client::NestClientError,
    bridge_id: String,
    operation: fauna_core::data::FeedSourceOperation,
    target: String,
) -> Outcome {
    match &e {
        fauna_client::NestClientError::Rpc(err) if err.is_guardian_approval_required() => {
            Outcome::RefusedByGuardian {
                bridge_id,
                operation: operation.as_str().to_string(),
                target,
            }
        }
        _ => Outcome::Failed(e.to_string()),
    }
}

pub(crate) async fn refresh(nest: Arc<NestClient>) -> Outcome {
    let client = BridgesClient::new(Arc::clone(&nest));
    let bridges: Vec<BridgeStatus> = match client.list().await {
        Ok(r) => r.bridges,
        Err(e) => return Outcome::Failed(e.to_string()),
    };
    // UNFILTERED — Nostr and Bluesky each have their own dedicated-page
    // consumer, and Bluesky's (`embed_bridge_card`, the Linked panel) needs
    // its real `BridgeStatus` + follows out of this SAME fetch. The shared
    // `is_unified_bridges_page_bridge` exclusion is applied at RENDER time
    // instead (`elements` below) — filtering here would starve a dedicated
    // page's embed exactly the way it once broke linux's Bluesky
    // notification-poll trigger reading this same reply (`ui/atproto.md`
    // § Migration: "apply the predicate at the page, not the fetch").
    //
    // Follows only mean anything for a linked, follows-capable bridge; asking
    // otherwise turns a correct refusal into a page error (the Nostr guard).
    let mut follows = BTreeMap::new();
    for b in &bridges {
        if b.linked && b.supports_follows {
            match client.list_follows(&b.id).await {
                Ok(r) => {
                    follows.insert(b.id.clone(), r.follows);
                }
                Err(e) => return Outcome::Failed(e.to_string()),
            }
        }
    }
    // Follow requests likewise exist only for a linked bridge that declares the
    // capability; asking one that does not turns a correct refusal into a page
    // error, so the flag is read first.
    let mut follow_requests = BTreeMap::new();
    for b in &bridges {
        if b.linked && b.supports_follow_requests {
            match client.list_follow_requests(&b.id).await {
                Ok(r) => {
                    follow_requests.insert(
                        b.id.clone(),
                        r.requests.iter().map(follow_request_row).collect(),
                    );
                }
                Err(e) => return Outcome::Failed(e.to_string()),
            }
        }
    }
    Outcome::Loaded {
        bridges,
        follows,
        follow_requests,
        plugins: None,
        plugin_cards: None,
    }
}

/// The page's own read: [`refresh`], plus this account's plugin settings
/// cards (`fauna.plugins.available`) and — for an admin — the installed
/// plugins (`fauna.plugins.list`), which only an admin may list.
async fn refresh_page(nest: Arc<NestClient>, admin: bool) -> Outcome {
    let mut outcome = refresh(Arc::clone(&nest)).await;
    if let Outcome::Loaded {
        plugins,
        plugin_cards,
        ..
    } = &mut outcome
    {
        let client = PluginsClient::new(nest);
        match client.available().await {
            Ok(available) => *plugin_cards = Some(available.into_iter().map(plugin_card).collect()),
            Err(e) => return Outcome::Failed(e.to_string()),
        }
        if admin {
            match client.list().await {
                Ok(listed) => {
                    *plugins = Some(listed.into_iter().map(installed_plugin_row).collect())
                }
                Err(e) => return Outcome::Failed(e.to_string()),
            }
        }
    }
    outcome
}

/// The device's outbox, lent to the gestures whose kind is `OfflineQueued`
/// ([`App::account_outbox`]; `None` before the account store is ready, when a
/// gesture sends as it always did).
pub(crate) fn offline_queue(
    outbox: &Option<Arc<fauna_sync_engine::offline_intent_queue::AccountOutbox>>,
) -> Option<Arc<dyn OfflineIntentQueue>> {
    outbox
        .clone()
        .map(|outbox| outbox as Arc<dyn OfflineIntentQueue>)
}

/// Fold an op's result back into the page. One function for both dispatch
/// paths, so they cannot disagree about what an outcome means.
/// Fold a re-read no gesture issued — the bridge list's own push resync
/// ([`resync_op`]) or the AT Protocol one (`settings::atproto_resync_op`),
/// each spawned and landing whenever the channel is drained. `resync_of` is [`BridgesState::gesture_gen`] as its op
/// was built: a read a gesture has folded since is dropped whole, its error
/// included (the newer fold set the slot from a newer read). One that is not
/// outlived lands without bumping — it is a read, not a gesture.
pub(crate) fn apply_resync(
    app: &mut App,
    outcome: Outcome,
    resync_of: crate::settings::GestureGen,
) {
    if app.bridges.gesture_gen.outlived(resync_of) {
        return;
    }
    match outcome {
        Outcome::Loaded { .. } => paint_loaded(app, outcome),
        other => apply_outcome(app, other),
    }
}

/// Paint an [`Outcome::Loaded`] — the one write of the page's rows.
fn paint_loaded(app: &mut App, outcome: Outcome) {
    let Outcome::Loaded {
        bridges,
        follows,
        follow_requests,
        plugins,
        plugin_cards,
    } = outcome
    else {
        return;
    };
    app.bridges.bridges = bridges;
    app.bridges.follows = follows;
    app.bridges.follow_requests = follow_requests;
    if let Some(plugins) = plugins {
        app.bridges.plugins = Some(plugins);
    }
    if let Some(cards) = plugin_cards {
        app.bridges.plugin_cards = cards;
    }
    app.errors.remove(&Page::Bridges);
}

pub fn apply_outcome(app: &mut App, outcome: Outcome) {
    match outcome {
        Outcome::Loaded { .. } => {
            app.bridges.gesture_gen.bump();
            paint_loaded(app, outcome);
        }
        Outcome::Resynced { read, resync_of } => apply_resync(app, *read, resync_of),
        Outcome::FollowQueued => {
            app.errors.remove(&Page::Bridges);
        }
        Outcome::PluginInstallOpened => {
            app.bridges.plugin_install_url.clear();
            app.bridges.plugin_install_opened = true;
            app.errors.remove(&Page::Bridges);
        }
        Outcome::PluginBindOpened => {
            app.bridges.plugin_bind_opened = true;
            app.errors.remove(&Page::Bridges);
        }
        Outcome::Failed(msg) => {
            app.errors.insert(Page::Bridges, msg);
        }
        Outcome::RefusedByGuardian {
            bridge_id,
            operation,
            target,
        } => {
            // Clause (b): the refusal STAYS on `error-message`. It is still a
            // real failure — the follow did not happen — and silencing it
            // because an ask is now offered would make the page claim success.
            app.errors
                .insert(Page::Bridges, t::SOURCE_BLOCKED.to_string());
            app.bridges
                .guardian_refused
                .insert((bridge_id, operation, target));
        }
        Outcome::FeedSourceRequested { requests } => {
            if !requests.is_empty() {
                app.family.own_feed_requests = requests;
            }
            app.errors.remove(&Page::Bridges);
        }
        Outcome::FeedSourceRequestFailed(e) => {
            // The ask's own typed refusals are the ward's to read verbatim —
            // the same one path the contacts half carves out, for the same
            // reason: here the guardian gate's own error would mislead.
            app.errors.insert(Page::Bridges, e);
        }
    }
}

// ── Paint ─────────────────────────────────────────────────────────────────────

/// The current value of a boolean setting, defaulting to `false` for any non-
/// boolean payload (a provider that mis-declared a `boolean` setting's value).
fn setting_bool(setting: &BridgeSetting) -> bool {
    matches!(setting.value, WireValue::Bool(true))
}

/// The current value of a string/select setting, or `""` for a non-string
/// payload.
fn setting_str(setting: &BridgeSetting) -> String {
    match &setting.value {
        WireValue::String(s) => s.clone(),
        _ => String::new(),
    }
}

/// A `select` setting's painted options: its options' LABELS, whatever the
/// wire type of their values (linux's `ComboRow` shape,
/// `views/bridges/detail.rs`). The Bluesky card's `write_through` carries
/// integer values, which a string-only read painted as no option at all.
fn select_labels(setting: &BridgeSetting) -> Vec<String> {
    setting
        .options
        .iter()
        .flatten()
        .map(|o| o.label.clone())
        .collect()
}

/// The label of the option whose value is the setting's current value; a
/// value no option carries paints as itself when it is a string.
fn select_shown(setting: &BridgeSetting) -> String {
    setting
        .options
        .iter()
        .flatten()
        .find(|o| o.value == setting.value)
        .map(|o| o.label.clone())
        .unwrap_or_else(|| setting_str(setting))
}

/// The wire value a chosen label commits: that option's own value (an
/// integer stays an integer); a choice no label names is sent as the string
/// it is.
fn select_wire_value(setting: &BridgeSetting, chosen: &str) -> WireValue {
    setting
        .options
        .iter()
        .flatten()
        .find(|o| o.label == chosen)
        .map(|o| o.value.clone())
        .unwrap_or_else(|| WireValue::String(chosen.to_string()))
}

/// The current value of a `number` setting (the search-policy cap), or `0`
/// for a non-integer or out-of-`i64`-range payload (a provider that
/// mis-declared a `number` setting's value).
fn setting_number(setting: &BridgeSetting) -> i64 {
    match setting.value {
        WireValue::Integer(n) => n.try_into().unwrap_or(0),
        _ => 0,
    }
}

pub fn elements(app: &App) -> Vec<Element> {
    let st = &app.bridges;
    let mut out = vec![Element::label(ids::PAGE_HEADING, t::TITLE)];

    // The ONE shared page filter — Nostr and Bluesky own dedicated pages
    // (module docs), never hand-rolled per client. Applied HERE (render time),
    // not in `refresh` — `st.bridges` is the app-wide unfiltered snapshot, so
    // `real_i` (the position `SetSelectSetting` resolves against) survives
    // unchanged while `display_i` renumbers 0-based over just this page's rows
    // (the scoped `bridge-card[i]` e2e contract, unaffected by an earlier
    // Nostr/Bluesky entry in the raw fetch order).
    let unified: Vec<(usize, &BridgeStatus)> = st
        .bridges
        .iter()
        .enumerate()
        .filter(|(_, b)| is_unified_bridges_page_bridge(&b.id))
        .collect();
    if unified.is_empty() && st.plugin_cards.is_empty() {
        // No unified-page bridge on this nest — untagged chrome, exactly like
        // linux's `StatusPage` placeholder (ui.yaml gives the empty-state no
        // id). `is_page_visible()` keys on `page-heading`, which is present.
        out.push(Element::chrome(t::NO_BRIDGES));
    }

    let bridges = unified.len();
    for (display_i, (real_i, bridge)) in unified.into_iter().enumerate() {
        bridge_card(st, &app.family, display_i, real_i, bridge, &mut out);
    }
    // Each installed plugin is one more `bridge-card`, after the bridges
    // (owner-ruled 2026-10-16: no card family of its own).
    for (i, card) in st.plugin_cards.iter().enumerate() {
        plugin_card_elements(st, bridges + i, i, card, &mut out);
    }
    if st.plugin_bind_opened {
        out.push(Element::chrome(t::PLUGIN_BIND_OPENED));
    }
    // The hosted-plugin section is an admin entry point: absent for a
    // non-admin, by the shared answer every element of it declares.
    let admin = fauna_client_account::admin_entry_possibility(app.am_i_admin);
    if admin.is_shown() {
        let mut section = Vec::new();
        plugin_elements(st, &mut section);
        // Declared where the seam can paint a folded reason (the offline
        // one) beside it: an enabled element with no label of its own. A
        // labelled input, or a control its own draft already disables, is
        // admitted by the answer above without declaring it.
        out.extend(section.into_iter().map(|e| {
            if e.enabled && e.label.is_none() {
                e.possible(admin.clone())
            } else {
                e
            }
        }));
    }
    out
}

/// The admin's hosted plugins (`bridges.md` § Hosted plugins on this page):
/// one `bridge-plugin-item` per installed plugin — its name, publisher and
/// runner status, each the shared row's text, and Uninstall behind an inline
/// confirm — then the install entry, the document URL an admin gives
/// (`third-party.md` § The runner contract → *The install-approval leg*).
/// Painted only while the `am_i_admin` gate passes.
fn plugin_elements(st: &BridgesState, out: &mut Vec<Element>) {
    const ITEM: &str = ids::BRIDGE_PLUGIN_ITEM;
    let resolve =
        |text: &fauna_core::localized::LocalizedText| text.resolve(fauna_i18n::strings::lookup);
    out.push(Element::chrome(t::PLUGINS_HEADING));
    // The three-state list: nothing until the read returned, then rows or
    // the empty line.
    if let Some(plugins) = &st.plugins {
        if plugins.is_empty() {
            out.push(Element::chrome(t::PLUGINS_EMPTY));
        }
        for (i, row) in plugins.iter().enumerate() {
            out.push(
                Element::label(ids::BRIDGE_PLUGIN_NAME, row.name.clone())
                    .attr("client_id", &row.client_id)
                    .within(ITEM, i),
            );
            out.push(
                Element::label(
                    ids::BRIDGE_PLUGIN_PUBLISHER,
                    resolve(&plugin_publisher_text(row)),
                )
                .within(ITEM, i),
            );
            out.push(
                Element::label(
                    ids::BRIDGE_PLUGIN_STATUS,
                    plugin_status_lines(row)
                        .iter()
                        .map(resolve)
                        .collect::<Vec<_>>()
                        .join("\n"),
                )
                .attr("state", &row.state)
                .within(ITEM, i),
            );
            let armed = st.plugin_uninstall_armed.as_deref() == Some(row.principal_id.as_slice());
            if armed {
                out.push(Element::chrome(t::plugin_uninstall_prompt(&row.name)).within(ITEM, i));
            }
            out.push(
                Element::gesture_button(
                    ids::BRIDGE_PLUGIN_UNINSTALL,
                    if armed {
                        t::PLUGIN_UNINSTALL_CONFIRM
                    } else {
                        t::PLUGIN_UNINSTALL
                    },
                    true,
                    Gesture::Bridges(Action::UninstallPlugin(row.principal_id.clone())),
                )
                .within(ITEM, i),
            );
            if armed {
                out.push(
                    Element::chrome_button(
                        t::PLUGIN_UNINSTALL_CANCEL,
                        Gesture::Bridges(Action::CancelUninstallPlugin),
                    )
                    .within(ITEM, i),
                );
            }
        }
    }
    out.push(
        Element::input_commit(
            ids::BRIDGE_PLUGIN_INSTALL_URL,
            st.plugin_install_url.clone(),
            Field::Bridges(BridgesField::PluginInstallUrl),
            Gesture::Bridges(Action::InstallPlugin),
        )
        .labelled(t::PLUGIN_INSTALL_LABEL),
    );
    let install =
        fauna_client_bridges::bridge_forms::plugin_install_possibility(&st.plugin_install_url);
    // Disabled from the answer, so the seam leaves it be: the reason rides
    // the button's own label, painted within eyeshot (walk invariant I8).
    let mut submit = Element::gesture_button(
        ids::BRIDGE_PLUGIN_INSTALL_SUBMIT,
        t::PLUGIN_INSTALL_SUBMIT,
        install.is_possible(),
        Gesture::Bridges(Action::InstallPlugin),
    );
    if let Some(reason) = install.reason() {
        submit = submit.labelled(crate::wizard::localized(reason));
    }
    out.push(submit.possible(install));
    if st.plugin_install_opened {
        out.push(Element::chrome(t::PLUGIN_INSTALL_OPENED));
    }
}

/// One account's settings card for an installed plugin, as one more
/// `bridge-card` (`third-party.md` § The principal model → *Hosted
/// principals*): the shared [`plugin_card`]'s name, badge and publisher as
/// text, its verb as the card's `bridge-action-button` — Connect while
/// unbound, Disconnect while bound — and, once bound, its settings through
/// the one settings renderer. The button carries the plugin's `client_id` and
/// a `bound` value, so a reader can tell which card is which plugin's and
/// whether it is connected: `bridge-card` itself has no per-card identity.
fn plugin_card_elements(
    st: &BridgesState,
    display_i: usize,
    plugin_i: usize,
    card: &PluginCard,
    out: &mut Vec<Element>,
) {
    let resolve =
        |text: &fauna_core::localized::LocalizedText| text.resolve(fauna_i18n::strings::lookup);
    out.push(
        Element::label(ids::BRIDGE_CARD_NAME, card.name.clone())
            .within(ids::BRIDGE_CARD, display_i),
    );
    out.push(
        Element::chrome(format!(
            "{}\n{}",
            resolve(&card.badge),
            resolve(&card.publisher)
        ))
        .within(ids::BRIDGE_CARD, display_i),
    );
    let (label, gesture, bound) = match &card.action {
        PluginCardAction::Connect => (
            t::PLUGIN_CONNECT,
            Action::ConnectPlugin(card.principal_id.clone()),
            false,
        ),
        PluginCardAction::Disconnect {
            binding_principal_id,
        } => (
            t::PLUGIN_DISCONNECT,
            Action::DisconnectPlugin(binding_principal_id.clone()),
            true,
        ),
    };
    out.push(
        Element::gesture_button(
            ids::BRIDGE_ACTION_BUTTON,
            label,
            true,
            Gesture::Bridges(gesture),
        )
        .attr("client_id", &card.client_id)
        .attr("bound", if bound { "true" } else { "false" })
        .within(ids::BRIDGE_CARD, display_i),
    );
    setting_elements(
        st,
        display_i,
        &SettingOwner::Plugin(card.principal_id.clone()),
        &card.settings,
        |setting| SelectTarget::PluginSetting {
            plugin: plugin_i,
            setting,
        },
        out,
    );
}

/// Embed one bridge's card — link form / linked card / settings / follows —
/// as a DEDICATED page's Linked-account panel (Bluesky today —
/// `ui/atproto.md` § Layout & flow: the shared `bridge-link-form`/`bridge-card`
/// components reused verbatim, zero new element IDs). Reads the SAME app-wide
/// `app.bridges` snapshot the unified Bridges page itself renders from — one
/// `fauna.bridges.list` fetch, shared by reference, so the two surfaces can
/// never disagree (mirrors linux's `sync_linked_panel`, which reads the shared
/// bridges snapshot rather than issuing a second list call). Always at display
/// index 0 — a dedicated page's embed is never one of several cards.
///
/// `bridge_id` absent from the fetch (no reply yet, or a nest built without
/// that provider's feature) still renders the honest unlinked surface — the
/// same "no status yet" case linux's own embed degrades to — rather than
/// nothing at all, so the panel is never silently blank.
pub(crate) fn embed_bridge_card(app: &App, bridge_id: &str, out: &mut Vec<Element>) {
    let st = &app.bridges;
    match st
        .bridges
        .iter()
        .enumerate()
        .find(|(_, b)| b.id == bridge_id)
    {
        Some((real_i, bridge)) => bridge_card(st, &app.family, 0, real_i, bridge, out),
        None => {
            let synthetic = BridgeStatus {
                id: bridge_id.to_string(),
                name: String::new(),
                available: true,
                linked: false,
                identity: None,
                mode: None,
                settings: Vec::new(),
                supports_follows: false,
                supports_follow_requests: false,
                link_modes: None,
                glyph: None,
                error: None,
                extra: Default::default(),
            };
            bridge_card(st, &app.family, 0, 0, &synthetic, out);
        }
    }
}

/// One bridge's inline card — every element registered `.within(ids::BRIDGE_CARD,
/// display_i)` so a scoped query reads exactly this bridge (module docs).
/// `real_i` is this bridge's actual position in `st.bridges` (may differ from
/// `display_i` when earlier entries were filtered out of this rendering, or
/// when a dedicated page embeds a single card at `display_i` 0) — the only
/// consumer is `setting_elements`'s `SetSelectSetting`, which resolves back
/// against the real, unfiltered list.
fn bridge_card(
    st: &BridgesState,
    fam: &crate::family::FamilyState,
    display_i: usize,
    real_i: usize,
    bridge: &BridgeStatus,
    out: &mut Vec<Element>,
) {
    // The bridge name — `bridge-card-name`, headed by a consented bridge app's
    // declared glyph through the shared `bridge_card_title` (`bridges.md`
    // § Coverage contract, outcome 11).
    out.push(
        Element::label(ids::BRIDGE_CARD_NAME, bridge_card_title(bridge))
            .within(ids::BRIDGE_CARD, display_i),
    );

    if bridge.linked {
        // Identity ("Handle: @user@domain") — `bridge-identity`.
        if let Some(identity) = &bridge.identity {
            out.push(
                Element::label(
                    ids::BRIDGE_IDENTITY,
                    format!("{}: {}", identity.label, identity.display),
                )
                .within(ids::BRIDGE_CARD, display_i),
            );
        }
        // The dual-purpose action button, in its Unlink role. Registered before
        // settings/follows so the shared unscoped `click("bridge-action-button",
        // index=i)` still lands on it.
        out.push(
            Element::gesture_button(
                ids::BRIDGE_ACTION_BUTTON,
                t::UNLINK_BRIDGE,
                true,
                Gesture::Bridges(Action::Unlink {
                    bridge_id: bridge.id.clone(),
                }),
            )
            .within(ids::BRIDGE_CARD, display_i),
        );
        // `real_i` — a picker is resolved back against the unfiltered
        // `st.bridges` by `apply_local`'s `SetSelectSetting` arm, not the
        // display position.
        setting_elements(
            st,
            display_i,
            &SettingOwner::Bridge(bridge.id.clone()),
            &bridge.settings,
            |setting| SelectTarget::BridgeSetting {
                bridge: real_i,
                setting,
            },
            out,
        );
        if bridge.supports_follows {
            follows_elements(st, display_i, bridge, out);
        }
        if bridge.supports_follow_requests {
            follow_request_elements(st, display_i, bridge, out);
        }
    } else {
        // The unlinked link form: one input per declared field, then the Link
        // button — ALWAYS rendered, even with no declared mode at all (a
        // dedicated-page embed of a bridge the nest hasn't registered a
        // provider for yet — `embed_bridge_card`'s synthetic-status case).
        // Matches linux's `build_bridge_detail_content`, whose Link/Unlink
        // pair gates only on `linked`, never on whether modes are declared.
        // A zero-field mode (ActivityPub `enable`) renders just the button
        // either way.
        //
        // When no mode applies the button stays rendered but goes DISABLED and
        // a reason renders beside it (`bridges.md` § Errors & edge cases —
        // disabled, not absent, and never live-but-inert). Before this, tui
        // dispatched `fauna.bridges.link` with an empty `mode` and let the nest
        // refuse — a round trip that threw away the specific explanation the
        // nest had already sent in `error` for a generic one.
        let block = fauna_client_bridges::link_block(
            bridge,
            // The count AFTER the shared platform filter — feeding the raw
            // declared count here is what made a web-only mode read as
            // linkable on tui.
            BridgesState::platform_modes(bridge).len(),
        );
        if let Some(mode) = BridgesState::primary_mode(bridge) {
            for f in &mode.fields {
                out.push(
                    Element::input(
                        format!("bridge-link-field-{}", f.key),
                        st.link_field(&bridge.id, &f.key),
                        Field::Bridges(BridgesField::LinkField {
                            bridge_id: bridge.id.clone(),
                            key: f.key.clone(),
                        }),
                    )
                    .labelled(f.label.clone())
                    .within(ids::BRIDGE_CARD, display_i),
                );
            }
        }
        if let Some(reason) = &block {
            out.push(
                Element::label(ids::BRIDGE_LINK_BLOCKED_REASON, reason.text())
                    .within(ids::BRIDGE_CARD, display_i),
            );
        }
        out.push(
            Element::gesture_button(
                ids::BRIDGE_ACTION_BUTTON,
                t::LINK_BRIDGE,
                block.is_none(),
                Gesture::Bridges(Action::Link {
                    bridge_id: bridge.id.clone(),
                    mode: BridgesState::primary_mode(bridge)
                        .map(|m| m.mode.clone())
                        .unwrap_or_default(),
                }),
            )
            // The shared answer, blocked by the reason painted above, so I8
            // holds the button to it.
            .possible(fauna_client_bridges::bridge_link_possibility(
                bridge,
                BridgesState::platform_modes(bridge).len(),
            ))
            .within(ids::BRIDGE_CARD, display_i),
        );
    }
    // One call per card, covering every operation: a card can carry a blocked
    // link and blocked follows at once, and they are independent asks.
    source_ask_rows(fam, st, bridge, display_i, out);
}

/// A setting row's id, `bridge-setting[<key>]` — keyed by the setting's own
/// key (the `settings-nav-row[<key>]` idiom), so a test addresses a setting by
/// what it is, never by its position in the provider's list.
fn setting_id(key: &str) -> String {
    format!("{}[{key}]", ids::BRIDGE_SETTING)
}

/// The metadata-driven settings rows of one card — a linked bridge's, or a
/// bound plugin's for this account — each `bridge-setting[<key>]`
/// ([`setting_id`]).
/// Booleans render as a toggle, `select` as a picker, `number` as a committing
/// input (the search-policy cap — `content-index.md` § Bridge content in the
/// Search corpus) and `string` / `text` as a committing text input (a
/// plugin's text setting — `bridges.md` § Bridge settings' Text shape); any
/// other type falls back to a read-only "label: value" line. `select_target`
/// names a picker's row for the [`SelectTarget`] indirection.
fn setting_elements(
    st: &BridgesState,
    display_i: usize,
    owner: &SettingOwner,
    settings: &[BridgeSetting],
    select_target: impl Fn(usize) -> SelectTarget,
    out: &mut Vec<Element>,
) {
    for (s_idx, setting) in settings.iter().enumerate() {
        match setting_control(&setting.setting_type) {
            SettingControl::Toggle => {
                let on = setting_bool(setting);
                out.push(
                    Element::checkbox_gesture(
                        setting_id(&setting.key),
                        setting.label.clone(),
                        on,
                        Gesture::Bridges(Action::ToggleSetting {
                            owner: owner.clone(),
                            key: setting.key.clone(),
                            value: !on,
                        }),
                    )
                    .within(ids::BRIDGE_CARD, display_i),
                );
            }
            SettingControl::Select => {
                out.push(
                    Element::select(
                        setting_id(&setting.key),
                        select_shown(setting),
                        select_target(s_idx),
                        select_labels(setting),
                    )
                    .labelled(setting.label.clone())
                    .within(ids::BRIDGE_CARD, display_i),
                );
            }
            SettingControl::Number | SettingControl::Text => {
                out.push(
                    Element::input_commit(
                        setting_id(&setting.key),
                        st.setting_field(owner, &setting.key),
                        Field::Bridges(BridgesField::Setting {
                            owner: owner.clone(),
                            key: setting.key.clone(),
                        }),
                        Gesture::Bridges(Action::CommitSetting {
                            owner: owner.clone(),
                            key: setting.key.clone(),
                        }),
                    )
                    .labelled(setting.label.clone())
                    .within(ids::BRIDGE_CARD, display_i),
                );
            }
            SettingControl::Unknown => {
                out.push(
                    Element::label(
                        setting_id(&setting.key),
                        format!("{}: {}", setting.label, setting_str(setting)),
                    )
                    .within(ids::BRIDGE_CARD, display_i),
                );
            }
        }
    }
}

/// The follows surface for a `supports_follows` bridge — the `bridge-follows-
/// list` anchor, one `bridge-follow-item` + `bridge-follow-remove` per follow,
/// then the `bridge-follow-id-input` / `bridge-follow-petname-input` add inputs
/// and the `bridge-add-follow-button`.
/// The ward's feed-source ask rows for ONE bridge card — the
/// `bridge-source-request-button` / `bridge-source-request-state` pair
/// (`family-safety.md` § Feed-source approvals). Both are `indexed` in ui.yaml
/// because a card can carry several: a blocked link AND two blocked follows are
/// three independent asks, each with its own verdict.
///
/// Pushes nothing at all in the common case, which is the whole design: it
/// paints only where the guardian gate has actually bitten. **No explicit
/// "is supervised" test is needed and none is written** — both inputs are
/// supervised-only by construction (`own_feed_requests` is gated on
/// `supervised_by` where the status read folds it in; `guardian_refused` fills
/// only on the nest's TYPED refusal), so an unsupervised account cannot reach
/// either branch. Deriving the gate from the data rather than re-testing it
/// means this surface cannot drift out of step with what the nest enforces.
///
/// Keyed on the ask data itself, never on the add-form buffers: `apply_local`
/// CLEARS `follow_id_input`/`follow_petname_input` when it dispatches the
/// follow, so by the time a refusal comes back the id the user typed is already
/// gone. A buffer-keyed row would therefore never paint at all.
///
/// Durable rows first, then session-only refusals — the contacts page's
/// ordering, for its reason: the durable list survives navigation and restart,
/// and is what makes the state honest on a fresh session that never saw the
/// refusal. A triple with a durable row is skipped in the second pass, so an
/// answered ask shows its verdict rather than offering the button again.
fn source_ask_rows(
    fam: &crate::family::FamilyState,
    st: &BridgesState,
    bridge: &BridgeStatus,
    card_index: usize,
    out: &mut Vec<Element>,
) {
    for ask in fam
        .own_feed_requests
        .iter()
        .filter(|r| r.bridge_id == bridge.id)
    {
        let text = if ask.approved_at.is_some() {
            // The prompt, not a retry: an approval is a single-use grant the
            // ward redeems by retrying, so spending it on a render the user did
            // not ask for would burn it — and a lapsed grant would then read as
            // a silent failure (§ Feed-source approvals).
            t::SOURCE_REQUEST_APPROVED
        } else {
            t::SOURCE_REQUEST_PENDING
        };
        out.push(
            Element::label(ids::BRIDGE_SOURCE_REQUEST_STATE, text.to_string())
                .within(ids::BRIDGE_CARD, card_index),
        );
    }
    for (b, operation, target) in &st.guardian_refused {
        if b != &bridge.id {
            continue;
        }
        // The shared answer: one ask per triple — a live one makes the button
        // absent (its state row above says what is outstanding).
        let ask = fauna_client_family::feed_request_possibility(
            &fam.own_feed_requests,
            b,
            operation,
            target,
        );
        if !ask.is_shown() {
            continue;
        }
        out.push(
            Element::gesture_button(
                ids::BRIDGE_SOURCE_REQUEST_BUTTON,
                t::SOURCE_REQUEST_BUTTON,
                true,
                Gesture::Bridges(Action::RequestFeedSource {
                    bridge_id: b.clone(),
                    operation: operation.clone(),
                    target: target.clone(),
                    // Display-only, and the bridge name is the one label still
                    // available: the follow's petname buffer is cleared at
                    // dispatch (above), so there is nothing more specific to
                    // carry without inventing it.
                    label: bridge.name.clone(),
                }),
            )
            .possible(ask)
            .within(ids::BRIDGE_CARD, card_index),
        );
    }
}

/// The follow requests waiting on a `supports_follow_requests` bridge
/// (`bridges.md` § Follow requests): the `bridge-follow-requests-list` heading
/// carrying the count — rendered with a zero count when the list is empty, the
/// list being where the user checks — then one `bridge-follow-request-item` with
/// its Approve and Refuse per request. Rows and two clicks only; the row text is
/// the shared `FollowRequestRow::display`, and both gestures hand back the
/// request's own id with no confirm.
fn follow_request_elements(
    st: &BridgesState,
    i: usize,
    bridge: &BridgeStatus,
    out: &mut Vec<Element>,
) {
    let rows = st
        .follow_requests
        .get(&bridge.id)
        .map(Vec::as_slice)
        .unwrap_or_default();
    out.push(
        Element::label(
            ids::BRIDGE_FOLLOW_REQUESTS_LIST,
            t::follow_requests(&rows.len().to_string()),
        )
        .within(ids::BRIDGE_CARD, i),
    );
    for row in rows {
        out.push(
            Element::label(ids::BRIDGE_FOLLOW_REQUEST_ITEM, row.display())
                .within(ids::BRIDGE_CARD, i),
        );
        out.push(
            Element::gesture_button(
                ids::BRIDGE_FOLLOW_REQUEST_APPROVE,
                t::APPROVE_FOLLOW_REQUEST,
                true,
                Gesture::Bridges(Action::ApproveFollowRequest {
                    bridge_id: bridge.id.clone(),
                    id: row.id.clone(),
                }),
            )
            .within(ids::BRIDGE_CARD, i),
        );
        out.push(
            Element::gesture_button(
                ids::BRIDGE_FOLLOW_REQUEST_REFUSE,
                t::REFUSE_FOLLOW_REQUEST,
                true,
                Gesture::Bridges(Action::RefuseFollowRequest {
                    bridge_id: bridge.id.clone(),
                    id: row.id.clone(),
                }),
            )
            .within(ids::BRIDGE_CARD, i),
        );
    }
}

fn follows_elements(st: &BridgesState, i: usize, bridge: &BridgeStatus, out: &mut Vec<Element>) {
    out.push(Element::label(ids::BRIDGE_FOLLOWS_LIST, t::FOLLOWS).within(ids::BRIDGE_CARD, i));
    if let Some(follows) = st.follows.get(&bridge.id) {
        for f in follows {
            out.push(
                Element::label(ids::BRIDGE_FOLLOW_ITEM, follow_display(f))
                    .within(ids::BRIDGE_CARD, i),
            );
            out.push(
                Element::gesture_button(
                    ids::BRIDGE_FOLLOW_REMOVE,
                    common::REMOVE,
                    true,
                    Gesture::Bridges(Action::RemoveFollow {
                        bridge_id: bridge.id.clone(),
                        id: f.id.clone(),
                    }),
                )
                .within(ids::BRIDGE_CARD, i),
            );
        }
    }
    // The add row: `bridge-follow-id-input`, `bridge-follow-petname-input`,
    // then `bridge-add-follow-button`.
    out.push(
        Element::input(
            ids::BRIDGE_FOLLOW_ID_INPUT,
            st.follow_id_input
                .get(&bridge.id)
                .cloned()
                .unwrap_or_default(),
            Field::Bridges(BridgesField::FollowId {
                bridge_id: bridge.id.clone(),
            }),
        )
        .labelled(t::ID_TO_FOLLOW)
        .within(ids::BRIDGE_CARD, i),
    );
    out.push(
        Element::input(
            ids::BRIDGE_FOLLOW_PETNAME_INPUT,
            st.follow_petname_input
                .get(&bridge.id)
                .cloned()
                .unwrap_or_default(),
            Field::Bridges(BridgesField::FollowPetname {
                bridge_id: bridge.id.clone(),
            }),
        )
        .labelled(t::PETNAME_OPTIONAL)
        .within(ids::BRIDGE_CARD, i),
    );
    let follow = fauna_client_bridges::bridge_forms::bridge_follow_possibility(
        &st.follow_id_input
            .get(&bridge.id)
            .cloned()
            .unwrap_or_default(),
    );
    out.push(
        Element::gesture_button(
            ids::BRIDGE_ADD_FOLLOW_BUTTON,
            t::ADD_FOLLOW,
            follow.is_possible(),
            Gesture::Bridges(Action::AddFollow {
                bridge_id: bridge.id.clone(),
            }),
        )
        .possible(follow)
        .within(ids::BRIDGE_CARD, i),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::authed_app;
    use fauna_client_family::family::FamilyFeedRequestInfo;
    use fauna_protocol::bridge_search_policy::SETTING_TYPE_NUMBER;
    use fauna_protocol::bridges_ui::{
        BridgeIdentity, BridgeLinkField, BridgeLinkMode, BridgeSettingOption,
    };

    fn dummy_nest() -> Arc<NestClient> {
        NestClient::new(
            "http://127.0.0.1:9".to_string(),
            fauna_core::identity::ActorKeypair::from_secret([7u8; 32]),
        )
    }

    // ── The `OfflineQueued` composer (account-offline-mutation.md) ──────────

    fn run_follow_ops(word: &'static str) -> (Vec<Outcome>, Vec<&'static str>) {
        let queue = Arc::new(fauna_client_testkit::RecordingQueue::new(word));
        let lent = || Some(queue.clone() as Arc<dyn OfflineIntentQueue>);
        let ops = vec![
            Op::AddFollow {
                nest: dummy_nest(),
                queue: lent(),
                bridge_id: "activitypub".into(),
                id: "@alice@example.com".into(),
                petname: None,
            },
            Op::RemoveFollow {
                nest: dummy_nest(),
                queue: lent(),
                bridge_id: "activitypub".into(),
                id: "@bob@example.com".into(),
            },
        ];
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let outcomes = ops.into_iter().map(|op| rt.block_on(op.run())).collect();
        let kinds = queue.queued().into_iter().map(|q| q.0).collect();
        (outcomes, kinds)
    }

    /// With no nest, a follow and an unfollow rest in the outbox (not sent
    /// into the dead connection); the page clears its error and leaves the
    /// follow list as the nest last said it was.
    #[test]
    fn follows_with_no_nest_are_queued_and_list_nothing() {
        let (outcomes, kinds) = run_follow_ops("disconnected");
        assert!(outcomes.iter().all(|o| matches!(o, Outcome::FollowQueued)));
        assert_eq!(
            kinds,
            vec!["fauna.bridges.add_follow", "fauna.bridges.remove_follow"]
        );

        let mut app = authed_app();
        app.errors.insert(Page::Bridges, "stale".into());
        let before = app.bridges.follows.clone();
        for outcome in outcomes {
            apply_outcome(&mut app, outcome);
        }
        assert_eq!(app.bridges.follows, before, "nothing listed");
        assert!(!app.errors.contains_key(&Page::Bridges));
    }

    /// Connected, both are sent as before (to this dummy nest they fail on the
    /// transport) and nothing is queued.
    #[test]
    fn follows_with_the_nest_connected_are_sent_not_queued() {
        let (outcomes, kinds) = run_follow_ops("connected");
        assert!(outcomes.iter().all(|o| matches!(o, Outcome::Failed(_))));
        assert!(kinds.is_empty());
    }

    fn setting(key: &str, type_: &str, value: WireValue) -> BridgeSetting {
        BridgeSetting {
            key: key.to_string(),
            label: format!("{key} label"),
            setting_type: type_.to_string(),
            value,
            options: None,
            extra: Default::default(),
        }
    }

    fn select_setting(key: &str, value: &str, opts: &[&str]) -> BridgeSetting {
        BridgeSetting {
            key: key.to_string(),
            label: format!("{key} label"),
            setting_type: "select".to_string(),
            value: WireValue::String(value.to_string()),
            options: Some(
                opts.iter()
                    .map(|o| BridgeSettingOption {
                        value: WireValue::String(o.to_string()),
                        label: o.to_uppercase(),
                        extra: Default::default(),
                    })
                    .collect(),
            ),
            extra: Default::default(),
        }
    }

    // ── Ward-side feed-source asks (family-safety.md § Feed-source approvals) ──
    //
    // What these pin, and why each is not vacuous: the surface has exactly two
    // inputs (the durable `own_feed_requests` list and the session-local
    // `guardian_refused` set) and one hard product rule (an approval is a GRANT
    // the ward redeems by retrying — never an auto-retry). A test that only
    // asserted "a row appeared" would pass against a surface that painted the
    // button unconditionally, which is precisely the failure the gate exists to
    // prevent.
    //
    // ⚠ The fixture bridge is `activitypub`, never `nostr`/`bluesky`: `elements()`
    // filters the page through `is_unified_bridges_page_bridge`, which drops
    // those two (they own dedicated pages). A `nostr` fixture renders NO card,
    // so every assertion here — the negative ones included — would pass
    // vacuously against any implementation at all. Measured: the first draft of
    // these tests did exactly that.

    fn a_feed_ask(
        bridge_id: &str,
        operation: &str,
        target: &str,
        approved: bool,
    ) -> FamilyFeedRequestInfo {
        FamilyFeedRequestInfo {
            bridge_id: bridge_id.to_string(),
            operation: operation.to_string(),
            target: target.to_string(),
            label: String::new(),
            created_at: 1,
            approved_at: approved.then_some(2),
            extra: Default::default(),
        }
    }

    /// An account that never hit the gate shows NEITHER element. This is the
    /// unsupervised case too: both inputs are supervised-only by construction,
    /// so "no rows" and "not supervised" are the same state here.
    #[test]
    fn no_refusal_and_no_ask_renders_no_source_elements() {
        let mut app = authed_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", Vec::new())];

        let out = elements(&app);

        assert!(
            !out.iter().any(|e| e.id == ids::BRIDGE_SOURCE_REQUEST_BUTTON
                || e.id == ids::BRIDGE_SOURCE_REQUEST_STATE),
            "the ask surface must paint only where the guardian gate actually bit; \
             an unconditional render would tell every unsupervised user their \
             account is supervised (family-safety.md § Feed-source approvals, \
             rule (a) of the contacts half)"
        );
    }

    /// A typed refusal this session offers the ask — and offers it for the
    /// refused triple only.
    #[test]
    fn a_guardian_refusal_offers_the_ask_button() {
        let mut app = authed_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", Vec::new())];
        apply_outcome(
            &mut app,
            Outcome::RefusedByGuardian {
                bridge_id: "activitypub".to_string(),
                operation: "follow".to_string(),
                target: "npub1abc".to_string(),
            },
        );

        let out = elements(&app);

        assert_eq!(
            out.iter()
                .filter(|e| e.id == ids::BRIDGE_SOURCE_REQUEST_BUTTON)
                .count(),
            1,
            "the refused follow must offer exactly one ask"
        );
        // Clause (b): the refusal is still a real failure and stays on
        // `error-message` — it is just no longer a dead end.
        assert_eq!(
            app.errors.get(&Page::Bridges).map(String::as_str),
            Some(t::SOURCE_BLOCKED),
            "the refusal must remain on error-message, and must NOT borrow \
             contacts' 'can only message approved contacts' text — this is \
             about sources, not people"
        );
    }

    /// The durable list wins over the session flag: once the ask has landed,
    /// the row shows its verdict instead of offering the button again.
    #[test]
    fn a_landed_ask_replaces_the_button_with_its_state() {
        let mut app = authed_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", Vec::new())];
        apply_outcome(
            &mut app,
            Outcome::RefusedByGuardian {
                bridge_id: "activitypub".to_string(),
                operation: "follow".to_string(),
                target: "npub1abc".to_string(),
            },
        );
        app.family.own_feed_requests = vec![a_feed_ask("activitypub", "follow", "npub1abc", false)];

        let out = elements(&app);

        assert!(
            !out.iter()
                .any(|e| e.id == ids::BRIDGE_SOURCE_REQUEST_BUTTON),
            "a triple with a durable ask must stop offering the button, else the \
             ward can ring the guardian repeatedly for one already-pending ask"
        );
        let state: Vec<&str> = out
            .iter()
            .filter(|e| e.id == ids::BRIDGE_SOURCE_REQUEST_STATE)
            .map(|e| e.text.as_str())
            .collect();
        assert_eq!(state, vec![t::SOURCE_REQUEST_PENDING]);
    }

    /// ⚠ The product rule with teeth: an APPROVED grant prompts the retry and
    /// the app never retries on its own. Asserting the *text* is what makes
    /// this non-vacuous — a surface that auto-retried would still render a row.
    #[test]
    fn an_approved_ask_prompts_the_retry_and_never_auto_retries() {
        let mut app = authed_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", Vec::new())];
        app.family.own_feed_requests = vec![a_feed_ask("activitypub", "follow", "npub1abc", true)];

        let out = elements(&app);

        let state: Vec<&str> = out
            .iter()
            .filter(|e| e.id == ids::BRIDGE_SOURCE_REQUEST_STATE)
            .map(|e| e.text.as_str())
            .collect();
        assert_eq!(
            state,
            vec![t::SOURCE_REQUEST_APPROVED],
            "approved must render the TRY AGAIN prompt (family-safety.md \
             § Feed-source approvals: 'an approval is a grant the ward redeems \
             by retrying; the app never auto-retries')"
        );
        // The approved state is a LABEL, never a button: rendering it as an
        // affordance is the first step toward redeeming the grant on paint. A
        // grant is single-use, so auto-redeeming burns it on a navigation the
        // user did not ask for, and the lapse then reads as a silent failure.
        // The retry the ward makes is the ORIGINAL gesture (Add Follow / Link),
        // which is still on the card and unchanged.
        assert!(
            !out.iter()
                .any(|e| e.id == ids::BRIDGE_SOURCE_REQUEST_BUTTON),
            "an approved ask must not still offer 'ask your guardian'"
        );
        assert!(
            out.iter().any(|e| e.id == ids::BRIDGE_ADD_FOLLOW_BUTTON),
            "the ward redeems the grant by retrying the original operation, so \
             that gesture must still be on the card"
        );
    }

    /// The grant is scoped to the whole `(bridge, operation, target)` triple —
    /// a different follow on the same bridge is a different ask.
    #[test]
    fn the_ask_state_is_keyed_on_the_whole_triple() {
        let mut app = authed_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", Vec::new())];
        app.family.own_feed_requests = vec![a_feed_ask("activitypub", "follow", "npub1abc", true)];

        assert_eq!(
            fauna_client_family::feed_request_state(
                &app.family.own_feed_requests,
                "activitypub",
                "follow",
                "npub1abc"
            ),
            Some(fauna_client_family::FeedRequestState::Approved)
        );
        assert_eq!(
            fauna_client_family::feed_request_state(
                &app.family.own_feed_requests,
                "activitypub",
                "follow",
                "npub1other"
            ),
            None,
            "one follow's grant must not light up another follow's row"
        );
        assert_eq!(
            fauna_client_family::feed_request_state(
                &app.family.own_feed_requests,
                "activitypub",
                "link",
                ""
            ),
            None,
            "a follow grant must not satisfy the bridge's LINK gate — a link ask \
             carries an empty target by construction"
        );
    }

    /// A graduated account drops its asks: no guardian to be waiting on, so a
    /// stale grant must not keep prompting a retry on a page that now links
    /// freely. (The nest drops the rows too; this is the client half.)
    #[test]
    fn an_unsupervised_account_renders_no_stale_ask() {
        let mut app = authed_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", Vec::new())];
        app.family.own_feed_requests = vec![a_feed_ask("activitypub", "follow", "npub1abc", true)];
        // What the status read does for an account with no guardian.
        app.family.own_feed_requests = Vec::new();

        let out = elements(&app);

        assert!(
            !out.iter().any(|e| e.id == ids::BRIDGE_SOURCE_REQUEST_STATE),
            "a graduated account must show no leftover ask state"
        );
    }

    /// A linked bridge: an identity, settings, and (by default) follows support.
    fn linked_bridge(id: &str, name: &str, settings: Vec<BridgeSetting>) -> BridgeStatus {
        BridgeStatus {
            id: id.to_string(),
            name: name.to_string(),
            available: true,
            linked: true,
            identity: Some(BridgeIdentity {
                label: "Handle".to_string(),
                value: format!("https://{id}.example"),
                display: format!("@user@{id}"),
                extra: Default::default(),
            }),
            mode: Some("enabled".to_string()),
            settings,
            supports_follows: true,
            supports_follow_requests: false,
            link_modes: None,
            glyph: None,
            error: None,
            extra: Default::default(),
        }
    }

    /// A consented bridge app's row paints its declared glyph before its name
    /// as the card's `bridge-card-name`; a first-party provider's row (no
    /// glyph) stays the bare name (`bridges.md` § Coverage contract, outcome 11).
    #[test]
    fn a_consented_bridge_apps_card_paints_its_declared_glyph() {
        let mut app = bridges_app();
        let mut matrix = linked_bridge("matrix", "Matrix", vec![]);
        matrix.glyph = Some("globe".to_string());
        app.bridges.bridges = vec![matrix, linked_bridge("activitypub", "ActivityPub", vec![])];
        let out = elements(&app);
        let titled = |i: usize, text: &str| {
            out.iter().any(|e| {
                e.id == ids::BRIDGE_CARD_NAME
                    && e.text == text
                    && e.path == vec![(ids::BRIDGE_CARD.to_string(), i)]
            })
        };
        assert!(
            titled(0, "🌐 Matrix"),
            "the consented bridge's row carries its glyph"
        );
        assert!(
            titled(1, "ActivityPub"),
            "a first-party row stays the bare name"
        );
    }

    /// A linked card carries its identity as `bridge-identity` and its follow
    /// add row as `bridge-follow-id-input` / `bridge-follow-petname-input`,
    /// all scoped inside `bridge-card[i]`.
    #[test]
    fn a_linked_card_tags_its_identity_and_follow_inputs() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", vec![])];
        let out = elements(&app);
        let identity = out
            .iter()
            .find(|e| e.id == ids::BRIDGE_IDENTITY)
            .expect("a linked card shows its identity");
        assert_eq!(identity.text, "Handle: @user@activitypub");
        for id in [
            ids::BRIDGE_FOLLOW_ID_INPUT,
            ids::BRIDGE_FOLLOW_PETNAME_INPUT,
        ] {
            let input = out.iter().find(|e| e.id == id).expect(id);
            assert!(
                matches!(input.role, crate::element::Role::Input(_)),
                "{id} is a text input"
            );
        }

        app.bridges.bridges = vec![unlinked_bridge("activitypub", "ActivityPub", "enable", &[])];
        assert!(
            !elements(&app).iter().any(|e| e.id == ids::BRIDGE_IDENTITY),
            "an unlinked card has no identity"
        );
    }

    /// An unlinked bridge declaring one link mode with `fields` (empty for the
    /// zero-field ActivityPub `enable` vehicle).
    fn unlinked_bridge(id: &str, name: &str, mode: &str, field_keys: &[&str]) -> BridgeStatus {
        BridgeStatus {
            id: id.to_string(),
            name: name.to_string(),
            available: true,
            linked: false,
            identity: None,
            mode: None,
            settings: vec![],
            supports_follows: true,
            supports_follow_requests: false,
            link_modes: Some(vec![BridgeLinkMode {
                mode: mode.to_string(),
                label: format!("{mode} label"),
                client_action: None,
                platform: None,
                fields: field_keys
                    .iter()
                    .map(|k| BridgeLinkField {
                        key: k.to_string(),
                        label: format!("{k} label"),
                        field_type: "text_input".to_string(),
                        placeholder: None,
                        extra: Default::default(),
                    })
                    .collect(),
                extra: Default::default(),
            }]),
            glyph: None,
            error: None,
            extra: Default::default(),
        }
    }

    fn bridges_app() -> App {
        let mut app = authed_app();
        app.page = Page::Bridges;
        app.bridges.nest = Some(dummy_nest());
        app
    }

    fn count_id(app: &App, id: &str) -> usize {
        elements(app).iter().filter(|e| e.id == id).count()
    }

    fn plugin_row(name: &str, id: u8) -> InstalledPluginRow {
        InstalledPluginRow {
            principal_id: vec![id; 16],
            name: name.into(),
            client_id: format!("https://plugins.example/{name}.json"),
            execution_form: "wasm".into(),
            publisher_domain: Some("plugins.example".into()),
            publisher_key: Some("did:key:pub".into()),
            development: false,
            state: "running".into(),
            faults: 0,
            last_fault: None,
            reason: None,
            bound_accounts: 0,
        }
    }

    /// The plugin list and its install entry are the admin's alone; a member
    /// sees neither, and an admin sees the entry even on a nest with no
    /// unified-page bridge.
    #[test]
    fn only_an_admin_sees_the_plugin_list_and_install_entry() {
        let mut app = bridges_app();
        app.bridges.plugins = Some(vec![plugin_row("Hello", 1)]);
        assert_eq!(count_id(&app, ids::BRIDGE_PLUGIN_INSTALL_URL), 0);
        assert_eq!(count_id(&app, ids::BRIDGE_PLUGIN_NAME), 0);

        app.am_i_admin = true;
        assert_eq!(count_id(&app, ids::BRIDGE_PLUGIN_INSTALL_URL), 1);
        assert_eq!(count_id(&app, ids::BRIDGE_PLUGIN_INSTALL_SUBMIT), 1);
        let reg = crate::automation::Registry::of(elements(&app));
        let scope = [(ids::BRIDGE_PLUGIN_ITEM.to_string(), 0)];
        for id in [
            ids::BRIDGE_PLUGIN_NAME,
            ids::BRIDGE_PLUGIN_PUBLISHER,
            ids::BRIDGE_PLUGIN_STATUS,
            ids::BRIDGE_PLUGIN_UNINSTALL,
        ] {
            assert_eq!(reg.count_scoped(id, &scope), 1, "{id} inside its item");
        }
        let out = elements(&app);
        let status = out
            .iter()
            .find(|e| e.id == ids::BRIDGE_PLUGIN_STATUS)
            .unwrap();
        assert!(status.attrs.contains(&("state".into(), "running".into())));
        let publisher = out
            .iter()
            .find(|e| e.id == ids::BRIDGE_PLUGIN_PUBLISHER)
            .unwrap();
        assert!(publisher.text.contains("did:key:pub"));
    }

    /// Install takes the trimmed draft into the op; a blank draft issues
    /// nothing; the opened card clears the draft and points at Connected apps.
    #[test]
    fn install_takes_the_url_draft_and_the_opened_card_clears_it() {
        let mut app = bridges_app();
        app.am_i_admin = true;
        assert!(apply_local(&mut app, Action::InstallPlugin).is_none());
        app.bridges.plugin_install_url = "  https://plugins.example/hello.json ".into();
        let Some(Op::InstallPlugin { document_url, .. }) =
            apply_local(&mut app, Action::InstallPlugin)
        else {
            panic!("an install op");
        };
        assert_eq!(document_url, "https://plugins.example/hello.json");
        apply_outcome(&mut app, Outcome::PluginInstallOpened);
        assert!(app.bridges.plugin_install_url.is_empty());
        assert!(
            elements(&app)
                .iter()
                .any(|e| e.text == t::PLUGIN_INSTALL_OPENED)
        );
    }

    /// Uninstall's first press only arms the confirm; the second press on the
    /// same row is what reaches the nest, and Keep closes it.
    #[test]
    fn uninstall_arms_a_confirm_and_only_the_second_press_reaches_the_nest() {
        let mut app = bridges_app();
        app.am_i_admin = true;
        app.bridges.plugins = Some(vec![plugin_row("Hello", 1), plugin_row("Other", 2)]);
        assert!(apply_local(&mut app, Action::UninstallPlugin(vec![1; 16])).is_none());
        assert!(
            elements(&app)
                .iter()
                .any(|e| e.text == t::PLUGIN_UNINSTALL_CONFIRM)
        );
        // Another row's press re-arms rather than uninstalling the first.
        assert!(apply_local(&mut app, Action::UninstallPlugin(vec![2; 16])).is_none());
        assert!(apply_local(&mut app, Action::CancelUninstallPlugin).is_none());
        assert!(app.bridges.plugin_uninstall_armed.is_none());
        assert!(apply_local(&mut app, Action::UninstallPlugin(vec![1; 16])).is_none());
        let Some(Op::UninstallPlugin { principal_id, .. }) =
            apply_local(&mut app, Action::UninstallPlugin(vec![1; 16]))
        else {
            panic!("the confirmed press uninstalls");
        };
        assert_eq!(principal_id, vec![1; 16]);
    }

    /// A read that did not ask for plugins leaves the admin's list as it was.
    #[test]
    fn a_bridges_only_read_keeps_the_plugin_list() {
        let mut app = bridges_app();
        app.bridges.plugins = Some(vec![plugin_row("Hello", 1)]);
        apply_outcome(
            &mut app,
            Outcome::Loaded {
                bridges: vec![],
                follows: BTreeMap::new(),
                follow_requests: BTreeMap::new(),
                plugins: None,
                plugin_cards: None,
            },
        );
        assert_eq!(app.bridges.plugins.as_ref().map(Vec::len), Some(1));
    }

    fn available_plugin(id: u8, binding: Option<u8>) -> fauna_protocol::plugins::AvailablePlugin {
        fauna_protocol::plugins::AvailablePlugin {
            principal_id: vec![id; 16],
            client_id: format!("https://plugins.example/{id}.json"),
            label: Some("Hello Plugin".into()),
            execution_form: "wasm".into(),
            binding_principal_id: binding.map(|b| fauna_protocol::ByteBuf::from(vec![b; 16])),
            settings: vec![setting(
                "greeting",
                "string",
                WireValue::String("hi".into()),
            )],
            ..Default::default()
        }
    }

    fn with_machine(app: &mut App) {
        app.settings.connected_apps.machine =
            Some(fauna_client_connected_apps::ConnectedAppsMachine::new(
                Arc::new(fauna_client_connected_apps::observer::NullObserver),
                Arc::new(fauna_client_connected_apps::FakeConnectedAppsNestApi::new()),
            ));
    }

    /// The button scoped within `bridge-card[i]`.
    fn card_button(app: &App, i: usize) -> Element {
        let reg = crate::automation::Registry::of(elements(app));
        assert_eq!(
            reg.count_scoped(
                ids::BRIDGE_ACTION_BUTTON,
                &[(ids::BRIDGE_CARD.to_string(), i)]
            ),
            1
        );
        elements(app)
            .into_iter()
            .filter(|e| e.id == ids::BRIDGE_ACTION_BUTTON)
            .nth(i)
            .unwrap()
    }

    fn button_gesture(el: Element) -> Action {
        match el.role {
            crate::element::Role::Button(Gesture::Bridges(a)) => a,
            _ => panic!("a Bridges button"),
        }
    }

    /// Every member sees each installed plugin as one more `bridge-card`
    /// after the bridges: unbound, its button Connects the install row and no
    /// settings render; the button names the plugin and its state for a
    /// reader, since `bridge-card` has no per-card identity.
    #[test]
    fn an_unbound_plugin_is_one_more_bridge_card_offering_connect() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", vec![])];
        app.bridges.plugin_cards = vec![plugin_card(available_plugin(3, None))];
        let button = card_button(&app, 1);
        assert_eq!(button.text, t::PLUGIN_CONNECT);
        assert!(
            button
                .attrs
                .contains(&("client_id".into(), "https://plugins.example/3.json".into()))
        );
        assert!(button.attrs.contains(&("bound".into(), "false".into())));
        assert!(matches!(button_gesture(button), Action::ConnectPlugin(id) if id == vec![3; 16]));
        assert!(
            !elements(&app).iter().any(|e| e.text == "greeting label"),
            "an unbound card renders no settings"
        );
    }

    /// Connect goes through the connected-apps machine — the card lands in
    /// its tray, answered there — and the page then points at Connected apps.
    #[test]
    fn connect_runs_through_the_connected_apps_machine_and_points_at_the_tray() {
        let mut app = bridges_app();
        app.bridges.plugin_cards = vec![plugin_card(available_plugin(3, None))];
        assert!(
            apply_local(&mut app, Action::ConnectPlugin(vec![3; 16])).is_none(),
            "no machine, no op"
        );
        with_machine(&mut app);
        let Some(Op::ConnectPlugin { principal_id, .. }) =
            apply_local(&mut app, Action::ConnectPlugin(vec![3; 16]))
        else {
            panic!("a connect op");
        };
        assert_eq!(principal_id, vec![3; 16]);
        apply_outcome(&mut app, Outcome::PluginBindOpened);
        assert!(
            elements(&app)
                .iter()
                .any(|e| e.text == t::PLUGIN_BIND_OPENED)
        );
    }

    /// Bound, the card's button Disconnects the BINDING row — never the
    /// install row — and the account's settings render, a text setting as a
    /// committing input whose commit writes `fauna.plugins.set_settings`.
    #[test]
    fn a_bound_plugin_disconnects_its_binding_and_edits_its_settings() {
        let mut app = bridges_app();
        with_machine(&mut app);
        app.bridges.plugin_cards = vec![plugin_card(available_plugin(3, Some(7)))];
        let button = card_button(&app, 0);
        assert_eq!(button.text, t::PLUGIN_DISCONNECT);
        assert!(button.attrs.contains(&("bound".into(), "true".into())));
        let action = button_gesture(button);
        assert!(matches!(&action, Action::DisconnectPlugin(id) if *id == vec![7; 16]));
        assert_eq!(
            action.wire_kind(),
            Some("fauna.principals.revoke"),
            "Disconnect is the roster's one verb"
        );
        let Some(Op::DisconnectPlugin {
            binding_principal_id,
            ..
        }) = apply_local(&mut app, action)
        else {
            panic!("a disconnect op");
        };
        assert_eq!(binding_principal_id, vec![7; 16]);

        let input = elements(&app)
            .into_iter()
            .find(|e| e.text == "hi" && matches!(e.role, crate::element::Role::InputCommit { .. }))
            .expect("the text setting renders its live value as a committing input");
        let owner = SettingOwner::Plugin(vec![3; 16]);
        let crate::element::Role::InputCommit { field, gesture } = input.role else {
            unreachable!()
        };
        assert_eq!(
            field,
            Field::Bridges(BridgesField::Setting {
                owner: owner.clone(),
                key: "greeting".into()
            })
        );
        set_field(
            &mut app.bridges,
            BridgesField::Setting {
                owner: owner.clone(),
                key: "greeting".into(),
            },
            "hello there".into(),
        );
        let Gesture::Bridges(commit) = gesture else {
            panic!("a Bridges commit")
        };
        assert_eq!(commit.wire_kind(), Some("fauna.plugins.set_settings"));
        let Some(Op::SetPluginSettings {
            principal_id,
            settings,
            ..
        }) = apply_local(&mut app, commit)
        else {
            panic!("a plugin settings op");
        };
        assert_eq!(principal_id, vec![3; 16], "settings key on the install row");
        assert_eq!(
            settings,
            BTreeMap::from([(
                "greeting".to_string(),
                WireValue::String("hello there".into())
            )])
        );
        assert!(
            !app.bridges
                .setting_inputs
                .contains_key(&(owner, "greeting".to_string())),
            "the buffer clears; the re-read repaints"
        );
    }

    /// Count occurrences of `id` scoped to one `bridge-card[index]` — the
    /// registry's own containment rule, asked through `Registry` itself, so this
    /// proves the scoped e2e query would read exactly that bridge.
    fn count_scoped(app: &App, id: &str, index: usize) -> usize {
        crate::automation::Registry::of(elements(app))
            .count_scoped(id, &[("bridge-card".to_string(), index)])
    }

    /// The ActivityPub e2e vehicle: an unlinked, zero-field `enable` bridge
    /// paints the page heading + exactly one action button and NO link fields —
    /// the shape `actions/bridges.py::link()` drives with an empty `fields` map.
    #[test]
    fn unlinked_zero_field_bridge_renders_only_the_action_button() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![unlinked_bridge("activitypub", "ActivityPub", "enable", &[])];

        assert_eq!(count_id(&app, "page-heading"), 1);
        assert_eq!(count_id(&app, "bridge-action-button"), 1);
        assert_eq!(
            elements(&app)
                .into_iter()
                .find(|e| e.id == "bridge-action-button")
                .unwrap()
                .text,
            t::LINK_BRIDGE
        );
        // No fields for `enable`, and none of the linked-only elements.
        assert!(
            !elements(&app)
                .iter()
                .any(|e| e.id.starts_with("bridge-link-field-"))
        );
        assert_eq!(count_id(&app, "bridge-follows-list"), 0);
    }

    /// A mode scoped to ANOTHER platform neither counts as applicable nor
    /// renders its fields on tui (the gap this filter closed). tui
    /// had NO platform filter before 2026-08-15: Nostr's `platform: "web"`
    /// NIP-07 mode counted toward `link_block`'s applicable count and, as the
    /// first declared mode, became `primary_mode` — rendering a form whose
    /// `client_action` (a browser extension) a terminal cannot perform, the
    /// live-but-inert control the link-block rule exists to prevent. With
    /// every declared mode scoped elsewhere, the correct render is the
    /// DISABLED button + the localized no-method reason.
    #[test]
    fn a_mode_scoped_to_another_platform_neither_counts_nor_renders_fields() {
        let mut app = bridges_app();
        // An id the unified Bridges page actually lists ("nostr" would be
        // excluded wholesale — it has its own dedicated page, bridges.md
        // § Scope — and the whole card would vacuously not render).
        let mut bridge = unlinked_bridge("activitypub", "ActivityPub", "nip07", &["pubkey"]);
        bridge
            .link_modes
            .as_mut()
            .unwrap()
            .iter_mut()
            .for_each(|m| m.platform = Some("web".to_string()));
        app.bridges.bridges = vec![bridge];

        // The web-only mode's fields must NOT render...
        assert!(
            !elements(&app)
                .iter()
                .any(|e| e.id.starts_with("bridge-link-field-")),
            "a web-scoped mode's fields rendered on tui"
        );
        // ...and the action button renders BLOCKED (disabled + reason), the
        // same shape as zero declared modes — because for tui that is what it
        // is.
        assert_eq!(count_id(&app, "bridge-action-button"), 1);
        assert_eq!(count_id(&app, "bridge-link-blocked-reason"), 1);
        assert_eq!(
            elements(&app)
                .into_iter()
                .find(|e| e.id == "bridge-link-blocked-reason")
                .unwrap()
                .text,
            t::NO_LINK_METHOD
        );
    }

    /// A bridge in the nest's degraded shape (`provider.status()` errored:
    /// `link_modes=None, error=Some(why)`) keeps its action button — rendered
    /// DISABLED, never absent — and paints the nest's own sentence beside it.
    ///
    /// Before this, tui rendered a live button and dispatched
    /// `fauna.bridges.link` with an empty `mode`, throwing away the specific
    /// explanation the nest had already sent for a generic round-trip refusal.
    #[test]
    fn a_degraded_bridge_disables_link_and_shows_the_nests_own_reason() {
        let mut app = bridges_app();
        let mut degraded = unlinked_bridge("activitypub", "ActivityPub", "enable", &[]);
        degraded.link_modes = None;
        degraded.error = Some("relay unreachable: connection refused".to_string());
        app.bridges.bridges = vec![degraded];

        // Disabled, not absent (`bridges.md` § Errors & edge cases).
        let button = elements(&app)
            .into_iter()
            .find(|e| e.id == "bridge-action-button")
            .expect("the action button stays rendered when linking is blocked");
        assert!(
            !button.enabled,
            "a bridge with no applicable mode must not offer a live Link control"
        );

        // The nest's explanation, verbatim and scoped to this card.
        assert_eq!(count_scoped(&app, "bridge-link-blocked-reason", 0), 1);
        assert_eq!(
            elements(&app)
                .into_iter()
                .find(|e| e.id == "bridge-link-blocked-reason")
                .unwrap()
                .text,
            "relay unreachable: connection refused"
        );
    }

    /// Degraded with no `error` on the wire: still blocked, but the reason falls
    /// back to the localized generic — never an empty line, never a live button.
    #[test]
    fn a_degraded_bridge_without_an_error_falls_back_to_the_generic_reason() {
        let mut app = bridges_app();
        let mut degraded = unlinked_bridge("activitypub", "ActivityPub", "enable", &[]);
        degraded.link_modes = None;
        app.bridges.bridges = vec![degraded];

        assert!(
            !elements(&app)
                .into_iter()
                .find(|e| e.id == "bridge-action-button")
                .unwrap()
                .enabled
        );
        assert_eq!(
            elements(&app)
                .into_iter()
                .find(|e| e.id == "bridge-link-blocked-reason")
                .unwrap()
                .text,
            t::NO_LINK_METHOD
        );
    }

    /// The guard against over-firing: an ordinary linkable bridge keeps a LIVE
    /// button and paints no reason at all.
    #[test]
    fn a_linkable_bridge_is_untouched_by_the_block() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![unlinked_bridge("activitypub", "ActivityPub", "enable", &[])];

        assert!(
            elements(&app)
                .into_iter()
                .find(|e| e.id == "bridge-action-button")
                .unwrap()
                .enabled
        );
        assert_eq!(count_id(&app, "bridge-link-blocked-reason"), 0);
    }

    /// A declared field renders as `bridge-link-field-{key}`, and linking reads
    /// that field's buffer into the `fauna.bridges.link` params.
    #[test]
    fn a_declared_field_renders_and_feeds_the_link_params() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![unlinked_bridge("bsky", "Bluesky", "oauth", &["handle"])];
        assert_eq!(count_id(&app, "bridge-link-field-handle"), 1);

        set_field(
            &mut app.bridges,
            BridgesField::LinkField {
                bridge_id: "bsky".to_string(),
                key: "handle".to_string(),
            },
            "  me.bsky.social  ".to_string(),
        );
        let op = apply_local(
            &mut app,
            Action::Link {
                bridge_id: "bsky".to_string(),
                mode: "oauth".to_string(),
            },
        )
        .expect("link returns an op");
        match op {
            Op::Link {
                bridge_id,
                mode,
                params,
                ..
            } => {
                assert_eq!(bridge_id, "bsky");
                assert_eq!(mode, "oauth");
                let WireValue::Map(m) = params else {
                    panic!("params is a map")
                };
                // Trimmed, keyed by the field key.
                assert_eq!(
                    m.get("handle"),
                    Some(&WireValue::String("me.bsky.social".to_string()))
                );
            }
            _ => panic!("expected Op::Link"),
        }
    }

    /// A linked bridge paints the Unlink button FIRST (so the shared unscoped
    /// `click("bridge-action-button", index=0)` lands on it) plus the follows
    /// surface; the action button carries the Unlink gesture.
    #[test]
    fn a_linked_bridge_paints_unlink_and_follows() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", vec![])];

        let els = elements(&app);
        let action_idx = els
            .iter()
            .position(|e| e.id == "bridge-action-button")
            .unwrap();
        let follows_idx = els
            .iter()
            .position(|e| e.id == "bridge-follows-list")
            .unwrap();
        assert!(
            action_idx < follows_idx,
            "the action button registers before the follows"
        );
        assert_eq!(els[action_idx].text, t::UNLINK_BRIDGE);
        assert_eq!(count_id(&app, "bridge-add-follow-button"), 1);
    }

    /// Rule 4: the follow button is blocked with the field's reason until an
    /// id is typed, and a press on a blank id refuses out loud, sending nothing.
    #[test]
    fn the_follow_button_waits_for_an_id_and_a_blank_press_says_why() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", vec![])];
        let follow = |app: &App| {
            elements(app)
                .into_iter()
                .find(|e| e.id == ids::BRIDGE_ADD_FOLLOW_BUTTON)
                .unwrap()
        };
        assert!(!follow(&app).enabled);
        assert!(
            apply_local(
                &mut app,
                Action::AddFollow {
                    bridge_id: "activitypub".into()
                }
            )
            .is_none()
        );
        assert_eq!(
            app.errors.get(&Page::Bridges).map(String::as_str),
            Some(t::FOLLOW_ID_REQUIRED)
        );
        app.bridges
            .follow_id_input
            .insert("activitypub".into(), "alice".into());
        assert!(follow(&app).enabled);
    }

    /// Follows on two bridges must be scope-addressable per bridge — the A6
    /// nesting lesson: a scoped `count("bridge-follow-item", scope="bridge-card[i]")`
    /// reads exactly that bridge, never the global total.
    #[test]
    fn follows_are_scoped_per_bridge_card() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![
            linked_bridge("activitypub", "ActivityPub", vec![]),
            linked_bridge("other", "Other", vec![]),
        ];
        app.bridges.follows.insert(
            "activitypub".to_string(),
            vec![
                BridgeFollow {
                    id: "a".to_string(),
                    petname: Some("Alice".to_string()),
                    created_at: None,
                    extra: None,
                    unknown_keys: Default::default(),
                },
                BridgeFollow {
                    id: "b".to_string(),
                    petname: None,
                    created_at: None,
                    extra: None,
                    unknown_keys: Default::default(),
                },
            ],
        );
        app.bridges.follows.insert(
            "other".to_string(),
            vec![BridgeFollow {
                id: "c".to_string(),
                petname: None,
                created_at: None,
                extra: None,
                unknown_keys: Default::default(),
            }],
        );

        assert_eq!(
            count_id(&app, "bridge-follow-item"),
            3,
            "global count is the sum"
        );
        assert_eq!(count_scoped(&app, "bridge-follow-item", 0), 2);
        assert_eq!(count_scoped(&app, "bridge-follow-item", 1), 1);
        // The petname wins over the raw id in the display.
        assert!(
            elements(&app)
                .iter()
                .any(|e| e.id == "bridge-follow-item" && e.text == "Alice")
        );
    }

    fn request_row(id: &str, address: &str, name: Option<&str>) -> FollowRequestRow {
        FollowRequestRow {
            id: id.to_string(),
            address: address.to_string(),
            name: name.map(str::to_string),
        }
    }

    fn requests_bridge() -> BridgeStatus {
        BridgeStatus {
            supports_follow_requests: true,
            ..linked_bridge("activitypub", "ActivityPub", vec![])
        }
    }

    /// A provider declaring `supports_follow_requests` paints the heading with
    /// the count, then one item + Approve + Refuse per request — and a bridge
    /// that does not declare it paints none of it (`bridges.md` § Follow
    /// requests → Layout).
    #[test]
    fn follow_requests_paint_a_counted_heading_and_a_row_per_request() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![requests_bridge()];
        app.bridges.follow_requests.insert(
            "activitypub".to_string(),
            vec![
                request_row("https://a.example/bob", "@bob@a.example", Some("Bob")),
                request_row("https://b.example/carol", "@carol@b.example", None),
            ],
        );

        let els = elements(&app);
        let heading = els
            .iter()
            .find(|e| e.id == "bridge-follow-requests-list")
            .expect("the heading renders");
        assert_eq!(heading.text, t::follow_requests("2"));
        let items: Vec<&str> = els
            .iter()
            .filter(|e| e.id == "bridge-follow-request-item")
            .map(|e| e.text.as_str())
            .collect();
        assert_eq!(items, ["Bob (@bob@a.example)", "@carol@b.example"]);
        assert_eq!(count_id(&app, "bridge-follow-request-approve"), 2);
        assert_eq!(count_id(&app, "bridge-follow-request-refuse"), 2);
        assert_eq!(count_scoped(&app, "bridge-follow-request-item", 0), 2);

        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", vec![])];
        assert_eq!(count_id(&app, "bridge-follow-requests-list"), 0);
        assert_eq!(count_id(&app, "bridge-follow-request-item"), 0);
    }

    /// An empty list keeps its heading with a zero count and paints no rows —
    /// the list is where the user checks, so it does not vanish.
    #[test]
    fn an_empty_follow_request_list_keeps_a_zero_count_heading() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![requests_bridge()];

        let els = elements(&app);
        let heading = els
            .iter()
            .find(|e| e.id == "bridge-follow-requests-list")
            .expect("the heading renders with no requests");
        assert_eq!(heading.text, t::follow_requests("0"));
        assert_eq!(count_id(&app, "bridge-follow-request-item"), 0);
    }

    /// Both gestures hand back the request's own id — not a row position — and
    /// differ only in the verdict.
    #[test]
    fn approve_and_refuse_resolve_the_request_by_its_own_id() {
        let mut app = bridges_app();
        for (action, want) in [
            (
                Action::ApproveFollowRequest {
                    bridge_id: "activitypub".to_string(),
                    id: "https://a.example/bob".to_string(),
                },
                true,
            ),
            (
                Action::RefuseFollowRequest {
                    bridge_id: "activitypub".to_string(),
                    id: "https://a.example/bob".to_string(),
                },
                false,
            ),
        ] {
            assert_eq!(
                action.wire_kind(),
                Some("fauna.bridges.resolve_follow_request")
            );
            match apply_local(&mut app, action).expect("a resolve returns an op") {
                Op::ResolveFollowRequest {
                    bridge_id,
                    id,
                    approve,
                    ..
                } => {
                    assert_eq!(bridge_id, "activitypub");
                    assert_eq!(id, "https://a.example/bob");
                    assert_eq!(approve, want);
                }
                _ => panic!("expected Op::ResolveFollowRequest"),
            }
        }
    }

    /// A boolean setting toggle carries the FLIPPED value, so a click sets the
    /// opposite of what is currently persisted (non-optimistic).
    #[test]
    fn a_boolean_setting_toggle_carries_the_flipped_value() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge(
            "activitypub",
            "ActivityPub",
            vec![setting(
                "auto_accept_follows",
                "boolean",
                WireValue::Bool(true),
            )],
        )];
        // The toggle is keyed by its setting: `bridge-setting[<key>]`.
        let toggle = elements(&app)
            .into_iter()
            .find(|e| e.id == "bridge-setting[auto_accept_follows]")
            .expect("the boolean setting renders under its keyed id");
        assert_eq!(toggle.text, "auto_accept_follows label");
        let gesture = match toggle.role {
            crate::element::Role::Checkbox { gesture, checked } => {
                assert!(checked, "reads the persisted `true`");
                gesture
            }
            _ => panic!("a boolean setting is a checkbox"),
        };
        match gesture {
            Gesture::Bridges(Action::ToggleSetting { key, value, .. }) => {
                assert_eq!(key, "auto_accept_follows");
                assert!(!value, "the tap produces the flipped value");
            }
            _ => panic!("expected a ToggleSetting gesture"),
        }
    }

    /// A `select` setting resolves its (bridge, setting) indices back to the key
    /// when committed — the Copy-safe indirection.
    #[test]
    fn a_select_setting_resolves_indices_to_its_key() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge(
            "activitypub",
            "ActivityPub",
            vec![
                setting("auto_accept_follows", "boolean", WireValue::Bool(false)),
                select_setting("default_visibility", "public", &["public", "unlisted"]),
            ],
        )];
        // The select renders under its keyed id with the persisted value's
        // LABEL and the option labels (linux's `ComboRow` shape); the chosen
        // label resolves back to its option's own wire value on commit.
        let sel = elements(&app)
            .into_iter()
            .find(|e| matches!(e.role, crate::element::Role::Select { .. }))
            .expect("the select setting renders");
        assert_eq!(sel.id, "bridge-setting[default_visibility]");
        assert_eq!(sel.text, "PUBLIC");

        let op = apply_local(
            &mut app,
            Action::SetSelectSetting {
                bridge: 0,
                setting: 1,
                value: "UNLISTED".to_string(),
            },
        )
        .expect("a select commit returns an op");
        match op {
            Op::SetSettings {
                bridge_id,
                settings,
                ..
            } => {
                assert_eq!(bridge_id, "activitypub");
                let WireValue::Map(m) = settings else {
                    panic!("settings is a map")
                };
                assert_eq!(
                    m.get("default_visibility"),
                    Some(&WireValue::String("unlisted".to_string()))
                );
            }
            _ => panic!("expected Op::SetSettings"),
        }
    }

    /// A `select` whose option values are integers (the Bluesky card's
    /// `write_through`: 0/1/2 labelled Disabled/Auto/Manual) paints its
    /// labels and the current one, and commits the chosen option's integer —
    /// before, it painted no option at all and could only send a string.
    #[test]
    fn an_integer_valued_select_paints_labels_and_commits_the_integer() {
        let mut app = bridges_app();
        let mut wt = setting("write_through", "select", WireValue::Integer(0));
        wt.options = Some(
            [(0, "Disabled"), (1, "Auto"), (2, "Manual")]
                .into_iter()
                .map(|(v, l)| BridgeSettingOption {
                    value: WireValue::Integer(v),
                    label: l.to_string(),
                    extra: Default::default(),
                })
                .collect(),
        );
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", vec![wt])];
        let sel = elements(&app)
            .into_iter()
            .find(|e| e.id == "bridge-setting[write_through]")
            .expect("the select setting renders");
        assert_eq!(sel.text, "Disabled");
        match &sel.role {
            crate::element::Role::Select { options, .. } => {
                assert_eq!(
                    options,
                    &vec!["Disabled".to_string(), "Auto".into(), "Manual".into()]
                );
            }
            _ => panic!("a select setting is a select"),
        }
        let op = apply_local(
            &mut app,
            Action::SetSelectSetting {
                bridge: 0,
                setting: 0,
                value: "Auto".to_string(),
            },
        )
        .expect("a select commit returns an op");
        let Op::SetSettings { settings, .. } = op else {
            panic!("expected Op::SetSettings")
        };
        let WireValue::Map(m) = settings else {
            panic!("settings is a map")
        };
        assert_eq!(m.get("write_through"), Some(&WireValue::Integer(1)));
    }

    /// A `number` setting with no local edit paints the LIVE value (not a
    /// blank buffer) as a committing input — the same live-fallback the first
    /// keystroke needs, proven at the render layer. Uses `activitypub`, not
    /// `nostr` — `nostr`/`bluesky` are filtered off THIS page (module docs;
    /// `elements()`'s `is_unified_bridges_page_bridge` predicate), so a
    /// render-level assertion against them would vacuously find nothing.
    #[test]
    fn a_number_setting_with_no_edit_paints_the_live_value() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge(
            "activitypub",
            "ActivityPub",
            vec![setting(
                "limit_posts_in_search",
                SETTING_TYPE_NUMBER,
                WireValue::Integer(1000),
            )],
        )];
        let input = elements(&app)
            .into_iter()
            .find(|e| matches!(e.role, crate::element::Role::InputCommit { .. }))
            .expect("the number setting renders as a committing input");
        assert_eq!(input.text, "1000");
        match input.role {
            crate::element::Role::InputCommit { field, gesture } => {
                assert_eq!(
                    field,
                    Field::Bridges(BridgesField::Setting {
                        owner: SettingOwner::Bridge("activitypub".to_string()),
                        key: "limit_posts_in_search".to_string(),
                    })
                );
                match gesture {
                    Gesture::Bridges(Action::CommitSetting { owner, key }) => {
                        assert_eq!(owner, SettingOwner::Bridge("activitypub".into()));
                        assert_eq!(key, "limit_posts_in_search");
                    }
                    _ => panic!("expected a CommitSetting gesture"),
                }
            }
            _ => unreachable!(),
        }
    }

    /// Committing a typed edit parses it, sends the parsed integer, and clears
    /// the buffer — the next paint owns the displayed text again (module docs:
    /// "the refresh that follows a mutation is what repaints").
    #[test]
    fn a_number_setting_commit_parses_and_clears_the_buffer() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge(
            "activitypub",
            "ActivityPub",
            vec![setting(
                "limit_posts_in_search",
                SETTING_TYPE_NUMBER,
                WireValue::Integer(1000),
            )],
        )];
        set_field(
            &mut app.bridges,
            BridgesField::Setting {
                owner: SettingOwner::Bridge("activitypub".to_string()),
                key: "limit_posts_in_search".to_string(),
            },
            "  500  ".to_string(),
        );
        let op = apply_local(
            &mut app,
            Action::CommitSetting {
                owner: SettingOwner::Bridge("activitypub".to_string()),
                key: "limit_posts_in_search".to_string(),
            },
        )
        .expect("a valid number commit returns an op");
        match op {
            Op::SetSettings {
                bridge_id,
                settings,
                ..
            } => {
                assert_eq!(bridge_id, "activitypub");
                let WireValue::Map(m) = settings else {
                    panic!("settings is a map")
                };
                assert_eq!(
                    m.get("limit_posts_in_search"),
                    Some(&WireValue::Integer(500))
                );
            }
            _ => panic!("expected Op::SetSettings"),
        }
        assert!(
            !app.bridges.setting_inputs.contains_key(&(
                SettingOwner::Bridge("activitypub".to_string()),
                "limit_posts_in_search".to_string()
            )),
            "the buffer clears so the next repaint reflects the nest's own value"
        );
    }

    /// Activating the input with no local edit re-commits the LIVE value
    /// (idempotent), rather than silently no-op-ing — the same fallback the
    /// paint uses.
    #[test]
    fn a_number_setting_commit_with_no_edit_resends_the_live_value() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge(
            "activitypub",
            "ActivityPub",
            vec![setting(
                "limit_posts_in_search",
                SETTING_TYPE_NUMBER,
                WireValue::Integer(1000),
            )],
        )];
        let op = apply_local(
            &mut app,
            Action::CommitSetting {
                owner: SettingOwner::Bridge("activitypub".to_string()),
                key: "limit_posts_in_search".to_string(),
            },
        )
        .expect("a no-edit commit still resends the live value");
        match op {
            Op::SetSettings { settings, .. } => {
                let WireValue::Map(m) = settings else {
                    panic!("settings is a map")
                };
                assert_eq!(
                    m.get("limit_posts_in_search"),
                    Some(&WireValue::Integer(1000))
                );
            }
            _ => panic!("expected Op::SetSettings"),
        }
    }

    /// An unparseable or negative buffer is refused client-side — no nest
    /// call — and the buffer is left INTACT so the user can see and fix what
    /// they typed (the `add_follow_with_a_blank_id_is_refused` shape).
    #[test]
    fn a_number_setting_commit_with_invalid_text_is_refused() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge(
            "activitypub",
            "ActivityPub",
            vec![setting(
                "limit_posts_in_search",
                SETTING_TYPE_NUMBER,
                WireValue::Integer(1000),
            )],
        )];
        set_field(
            &mut app.bridges,
            BridgesField::Setting {
                owner: SettingOwner::Bridge("activitypub".to_string()),
                key: "limit_posts_in_search".to_string(),
            },
            "lots".to_string(),
        );
        let op = apply_local(
            &mut app,
            Action::CommitSetting {
                owner: SettingOwner::Bridge("activitypub".to_string()),
                key: "limit_posts_in_search".to_string(),
            },
        );
        assert!(op.is_none(), "unparseable text must not reach the nest");
        assert_eq!(
            app.bridges.setting_inputs.get(&(
                SettingOwner::Bridge("activitypub".to_string()),
                "limit_posts_in_search".to_string()
            )),
            Some(&"lots".to_string()),
            "the bad text stays visible for the user to fix"
        );
    }

    /// Add-follow reads the per-bridge buffers, trims, drops an empty petname,
    /// and clears both buffers so the next visit starts blank.
    #[test]
    fn add_follow_reads_and_clears_the_buffers() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", vec![])];
        set_field(
            &mut app.bridges,
            BridgesField::FollowId {
                bridge_id: "activitypub".to_string(),
            },
            "  @alice@example.social  ".to_string(),
        );
        let op = apply_local(
            &mut app,
            Action::AddFollow {
                bridge_id: "activitypub".to_string(),
            },
        )
        .expect("add-follow returns an op");
        match op {
            Op::AddFollow {
                bridge_id,
                id,
                petname,
                ..
            } => {
                assert_eq!(bridge_id, "activitypub");
                assert_eq!(id, "@alice@example.social");
                assert_eq!(petname, None, "a blank petname is dropped");
            }
            _ => panic!("expected Op::AddFollow"),
        }
        assert!(!app.bridges.follow_id_input.contains_key("activitypub"));
    }

    /// An empty "ID to follow" is refused client-side — no nest call.
    #[test]
    fn add_follow_with_a_blank_id_is_refused() {
        let mut app = bridges_app();
        app.bridges.bridges = vec![linked_bridge("activitypub", "ActivityPub", vec![])];
        let op = apply_local(
            &mut app,
            Action::AddFollow {
                bridge_id: "activitypub".to_string(),
            },
        );
        assert!(op.is_none(), "a blank follow id must not reach the nest");
    }

    /// Folding a `Failed` outcome lands on the page error; a `Loaded` clears it.
    #[test]
    fn the_fold_bridges_a_failure_onto_the_page_error() {
        let mut app = bridges_app();
        apply_outcome(&mut app, Outcome::Failed("nope".to_string()));
        assert_eq!(
            app.errors.get(&Page::Bridges).map(String::as_str),
            Some("nope")
        );

        apply_outcome(
            &mut app,
            Outcome::Loaded {
                bridges: vec![],
                follows: BTreeMap::new(),
                follow_requests: BTreeMap::new(),
                plugins: None,
                plugin_cards: None,
            },
        );
        assert!(
            !app.errors.contains_key(&Page::Bridges),
            "a successful load clears it"
        );
    }

    /// The bridge list's push re-read (`StaleSurfaces::bridges`, the nest's
    /// `fauna.bridges.push.link_changed`) paints what it read — the link an
    /// OAuth callback stored shows with no navigation — and is a read, not a
    /// gesture: it does not bump the generation.
    #[test]
    fn a_link_push_re_read_paints_the_bridge_list() {
        let mut app = bridges_app();
        let op = resync_op(&app.bridges, false).expect("signed in");
        let Op::Resync { resync_of, .. } = op else {
            panic!("the push re-read is a Resync");
        };
        let before = app.bridges.gesture_gen;
        apply_outcome(
            &mut app,
            Outcome::Resynced {
                read: Box::new(Outcome::Failed("nope".to_string())),
                resync_of,
            },
        );
        assert_eq!(
            app.errors.get(&Page::Bridges).map(String::as_str),
            Some("nope")
        );
        assert!(
            !app.bridges.gesture_gen.outlived(before),
            "a read, not a gesture"
        );
    }

    /// A push re-read built before a gesture folded is dropped whole: the
    /// gesture's own re-read is newer than anything it could carry.
    #[test]
    fn a_link_push_re_read_a_gesture_outlived_is_dropped() {
        let mut app = bridges_app();
        let Some(Op::Resync { resync_of, .. }) = resync_op(&app.bridges, false) else {
            panic!("the push re-read is a Resync");
        };
        app.bridges.gesture_gen.bump();
        apply_outcome(
            &mut app,
            Outcome::Resynced {
                read: Box::new(Outcome::Failed("stale".to_string())),
                resync_of,
            },
        );
        assert!(!app.errors.contains_key(&Page::Bridges));
    }
}
