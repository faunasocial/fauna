//! UniFFI façade for the `fauna.payments.*` Layer-3 WS-RPC kinds — Pillar 3
//! of `docs/goal/behavior/monetization.md`: the author-side payment-provider
//! configuration (profile Tiers-tab §4 provider section) and the buyer-side
//! claim-code redemption (`subscription-settings` page).
//!
//! [`FfiPaymentsClient`] wraps `fauna_client_payments::PaymentsClient` (which
//! in turn wraps the shared `NestClient`); the mirror records below are the
//! FFI-visible shape of `fauna_protocol::payments::*`. The Rust-native Linux
//! app calls the same `PaymentsClient` directly — this seam gives Apple /
//! Windows / Android the identical surface over UniFFI.
//!
//! `ActorId` crosses as `Vec<u8>` (32 bytes) and `Timestamp` as `u64`
//! (microseconds), matching `subscriptions_client.rs`. All conversions are
//! total field maps: adding a field to the protocol types is a compile error
//! here, so the mirror can't silently drift (priority #1/#4).

use std::sync::Arc;

use fauna_client::NestClient;
use fauna_client_payments::PaymentsClient;
use fauna_client_payments::payments::{ClaimItem, ClaimMintReply, ClaimRedeemReply, ProviderItem};

use crate::{FfiError, stringify};

// ── record mirrors ─────────────────────────────────────────────────────

/// FFI mirror of [`fauna_protocol::payments::ProviderItem`] — one configured
/// provider as the author sees it. Deliberately carries no webhook secret
/// (the list reply omits it; changing it means re-entering it in the form).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FfiProviderItem {
    pub kind: String,
    pub tier: String,
    /// Config creation time in microseconds since the Unix epoch.
    pub created_at: u64,
    /// Evidence-based provider-status stamps (monetization.md § Pillar 3 →
    /// "Provider status — evidence-based, no ping"), epoch **seconds**
    /// (unlike `created_at`'s microseconds). `None`/`None` = no webhook
    /// delivery seen yet. Feed both into `value_format::provider_status_label`
    /// for the §4 status badge — never re-derive the branch per-app.
    pub last_verified_at: Option<u64>,
    pub last_rejected_at: Option<u64>,
    /// The product the tier is sold as, in the provider's own reference
    /// (Stripe: the Payment Link id) — `None` = every verified payment maps
    /// to the tier (monetization.md § Pillar 3 → *Configuration*). Not a
    /// secret: the §4 form pre-fills it from here.
    pub product_ref: Option<String>,
}

impl From<ProviderItem> for FfiProviderItem {
    fn from(p: ProviderItem) -> Self {
        FfiProviderItem {
            kind: p.kind,
            tier: p.tier,
            created_at: p.created_at.0,
            last_verified_at: p.last_verified_at,
            last_rejected_at: p.last_rejected_at,
            product_ref: p.product_ref,
        }
    }
}

/// FFI mirror of [`fauna_protocol::payments::ClaimRedeemReply`] — the
/// entitlement a redeemed claim code binds to the calling actor.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FfiClaimRedeemReply {
    /// The creator whose tier the claim entitles (32-byte `ActorId`).
    pub author: Vec<u8>,
    pub tier: String,
    /// End of the paid window in microseconds since the Unix epoch; `None` =
    /// no expiry until a refund voids it.
    pub valid_until: Option<u64>,
    /// `true` → the grant enqueued for the creator's client to mint the
    /// KeyBlob (client-minted tier, the default — same queue subscribe
    /// uses); `false` → already active (a window
    /// extension).
    pub queued: bool,
}

impl From<ClaimRedeemReply> for FfiClaimRedeemReply {
    fn from(r: ClaimRedeemReply) -> Self {
        FfiClaimRedeemReply {
            author: r.author.0.to_vec(),
            tier: r.tier,
            valid_until: r.valid_until.map(|t| t.0),
            queued: r.queued,
        }
    }
}

/// FFI mirror of [`fauna_protocol::payments::ClaimMintReply`] — the freshly
/// minted claim code (author-side, manual/no-API providers).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FfiClaimMintReply {
    pub code: String,
    pub tier: String,
    /// End of the paid window in microseconds since the Unix epoch; `None` =
    /// no expiry until the author voids it.
    pub valid_until: Option<u64>,
}

impl From<ClaimMintReply> for FfiClaimMintReply {
    fn from(r: ClaimMintReply) -> Self {
        FfiClaimMintReply {
            code: r.code,
            tier: r.tier,
            valid_until: r.valid_until.map(|t| t.0),
        }
    }
}

/// FFI mirror of [`fauna_protocol::payments::ClaimItem`] — one claim code as
/// the author sees it (the audit surface for BOTH manually- and
/// webhook-minted codes).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FfiClaimItem {
    pub code: String,
    pub tier: String,
    /// `"manual"` for an author-minted code, else the provider kind that
    /// minted it (`"fake"`, `"stripe"`, …).
    pub provider: String,
    pub valid_until: Option<u64>,
    pub created_at: u64,
    /// Who redeemed it, if anyone — absent means still unredeemed (32-byte
    /// `ActorId`).
    pub redeemed_by: Option<Vec<u8>>,
    pub redeemed_at: Option<u64>,
    /// Set when a refund/dispute voided an unredeemed claim.
    pub voided_at: Option<u64>,
}

impl From<ClaimItem> for FfiClaimItem {
    fn from(c: ClaimItem) -> Self {
        FfiClaimItem {
            code: c.code,
            tier: c.tier,
            provider: c.provider,
            valid_until: c.valid_until.map(|t| t.0),
            created_at: c.created_at.0,
            redeemed_by: c.redeemed_by.map(|a| a.0.to_vec()),
            redeemed_at: c.redeemed_at.map(|t| t.0),
            voided_at: c.voided_at.map(|t| t.0),
        }
    }
}

/// Every registered payment-provider kind — the provider form's kind select
/// enumerates these. Re-exported from the `fauna-payments` adapter registry,
/// the same list the nest's `providers.set` validates against.
#[uniffi::export]
pub fn payments_known_kinds() -> Vec<String> {
    fauna_client_payments::known_kinds()
        .iter()
        .map(|k| k.to_string())
        .collect()
}

/// The exact URL a creator registers at their provider's dashboard for
/// `kind` — the §4 provider form previews it live as the kind select
/// changes. Derived from the same constant the nest registers its ingress
/// route from, so a client can never hand-assemble a stale path.
#[uniffi::export]
pub fn payments_webhook_url(base_url: String, author_id_hex: String, kind: String) -> String {
    fauna_client_payments::webhook_url(&base_url, &author_id_hex, &kind)
}

/// The post-checkout redirect URL a creator pastes into `kind`'s checkout
/// settings so a paying visitor lands on their site's return door and sees
/// their claim code. `site_url` is the creator's web site origin (the door
/// resolves the owner from the `Host`), not the nest URL.
#[uniffi::export]
pub fn payments_return_url(site_url: String, kind: String) -> String {
    fauna_client_payments::return_url(&site_url, &kind)
}

/// `subscription-provider-form-return-url-copy-button`:
/// [`fauna_client_payments::return_url_copy_possibility`] over the creator's
/// web-site origin (`None` while there is no public web address).
#[uniffi::export]
pub fn payments_return_url_copy_possibility(
    site_origin: Option<String>,
) -> fauna_core::possibility::Possibility {
    fauna_client_payments::return_url_copy_possibility(site_origin.as_deref())
}

// ── FfiPaymentsClient ──────────────────────────────────────────────────

/// UniFFI handle for the `fauna.payments.*` kinds. Construct via
/// [`crate::nest_client::FfiNestClient::payments`]; methods are exposed to
/// Swift as `async throws` and Kotlin as `suspend fun`.
#[derive(uniffi::Object)]
pub struct FfiPaymentsClient {
    nest: Arc<NestClient>,
}

impl FfiPaymentsClient {
    pub(crate) fn from_nest(nest: Arc<NestClient>) -> Arc<Self> {
        Arc::new(Self { nest })
    }

    fn client(&self) -> PaymentsClient<Arc<NestClient>> {
        PaymentsClient::new(Arc::clone(&self.nest))
    }
}

#[fauna_uniffi_async::export]
impl FfiPaymentsClient {
    /// `fauna.payments.providers.set` — upsert the calling author's config
    /// for one provider kind (kind + webhook-verification secret + entitled
    /// tier + the optional product the tier is sold as — `None` keeps the
    /// saved product, an empty string clears it; a form that shows the field
    /// passes what it shows). Returns whether the config was saved. Typed
    /// errors: `fauna.payments.{unknown_provider,tier_not_found,malformed}`.
    pub async fn providers_set(
        &self,
        kind: String,
        webhook_secret: String,
        tier: String,
        product_ref: Option<String>,
    ) -> Result<bool, FfiError> {
        self.client()
            .providers_set(kind, webhook_secret, tier, product_ref)
            .await
            .map_err(stringify)
    }

    /// `fauna.payments.providers.list` — the calling author's own configured
    /// providers, ascending by kind; rows never carry the webhook secret.
    /// Replay-safe pure read.
    pub async fn providers_list(&self) -> Result<Vec<FfiProviderItem>, FfiError> {
        self.client()
            .providers_list()
            .await
            .map(|rows| rows.into_iter().map(FfiProviderItem::from).collect())
            .map_err(stringify)
    }

    /// `fauna.payments.providers.remove` — delete the calling author's
    /// config for one provider kind. Idempotent; returns whether a row was
    /// removed.
    pub async fn providers_remove(&self, kind: String) -> Result<bool, FfiError> {
        self.client()
            .providers_remove(kind)
            .await
            .map_err(stringify)
    }

    /// `fauna.payments.claims.redeem` — bind a post-payment claim code to
    /// the calling actor; the entitlement lands through Pillar 1's grant
    /// queue. Typed errors:
    /// `fauna.payments.claim_{not_found,already_redeemed,voided}`.
    pub async fn claims_redeem(&self, code: String) -> Result<FfiClaimRedeemReply, FfiError> {
        self.client()
            .claims_redeem(code)
            .await
            .map(FfiClaimRedeemReply::from)
            .map_err(stringify)
    }

    /// The redeem gesture across nests — the native twin of
    /// [`fauna_client_payments::PaymentsClient::claims_redeem_across_nests`]
    /// (the web SPA's twin is `fauna-wasm`'s `paymentsClaimsRedeemAcrossNests`):
    /// [`Self::claims_redeem`] when `author_home_url` is `None` or blank, and
    /// for a code minted by an author homed on another nest the redeem carrying
    /// the home and the redeemer's own signed intent (`monetization.md`
    /// § Pillar 3 → *Which nest an in-app redeem binds on*).
    /// `redeemer_secret` is the caller's own 32-byte identity seed;
    /// `author_id` is the 32-byte `ActorId` whose code it is.
    pub async fn claims_redeem_across_nests(
        &self,
        code: String,
        redeemer_secret: Vec<u8>,
        author_id: Vec<u8>,
        author_home_url: Option<String>,
    ) -> Result<FfiClaimRedeemReply, FfiError> {
        let redeemer = crate::keypair_from_bytes(&redeemer_secret)?;
        let author = crate::bytes_to_actor_id(&author_id)?;
        self.client()
            .claims_redeem_across_nests(code, &redeemer, author, author_home_url)
            .await
            .map(FfiClaimRedeemReply::from)
            .map_err(|e| match e {
                fauna_protocol::CrossNestError::Nest(e) => stringify(e),
                other => crate::general_err(other),
            })
    }

    /// `fauna.payments.claims.mint` — the author mints a claim code manually,
    /// for a no-API provider (bank transfer, cash, …) already paid
    /// out-of-band. Always `provider = "manual"`; the nest rejects a `tier`
    /// that isn't one of the author's own tiers.
    pub async fn claims_mint(
        &self,
        tier: String,
        valid_until: Option<u64>,
    ) -> Result<FfiClaimMintReply, FfiError> {
        self.client()
            .claims_mint(tier, valid_until.map(fauna_core::data::Timestamp))
            .await
            .map(FfiClaimMintReply::from)
            .map_err(stringify)
    }

    /// `fauna.payments.claims.list` — the calling author's own claim codes,
    /// newest first; the audit surface for BOTH manually-minted and
    /// webhook-minted codes. Replay-safe pure read.
    pub async fn claims_list(&self) -> Result<Vec<FfiClaimItem>, FfiError> {
        self.client()
            .claims_list()
            .await
            .map(|rows| rows.into_iter().map(FfiClaimItem::from).collect())
            .map_err(stringify)
    }

    /// `fauna.payments.claims.void` — the author withdraws one of their own
    /// claim codes: unredeemed → it stops redeeming (app and web); redeemed →
    /// the redeemer's entitlement to its tier ends too, as a refund ends it.
    /// Idempotent. Typed error: `fauna.payments.claim_not_found`. Returns the
    /// void's stamp (micros) — the same value `claims_list` then carries.
    pub async fn claims_void(&self, code: String) -> Result<u64, FfiError> {
        self.client()
            .claims_void(code)
            .await
            .map(|t| t.0)
            .map_err(stringify)
    }
}
