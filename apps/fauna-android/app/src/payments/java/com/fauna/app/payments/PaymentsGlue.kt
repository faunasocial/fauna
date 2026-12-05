package com.fauna.app.payments

import com.fauna.app.core.ApiClient
import com.fauna.app.core.WebPublishStore
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.StateFlow
import com.fauna.app.core.HexUtil

/**
 * The `payments` plane's glue — **the built half** (`dynamic-features.md`
 * § Platform-family surface excision). Compiled into `debug` and `release`
 * only; `storeSafe` compiles the twin in `src/noPayments/` instead, and the two
 * files are the complete list of android code that may name a `payments` FFI
 * symbol.
 *
 * Everything here is pure glue over `FfiNestClient.payments()` (the shared
 * `fauna-client-payments`, priority #2), mapping the FFI records into the
 * app-owned [ProviderItem] / [ClaimItem] seam types so no shared file has to
 * name a symbol the excised bindings lack. It lifts the linux lead
 * verbatim in behavior; only the return types changed.
 *
 * **Why extensions rather than members of `ApiClient`:** these lived as
 * `ApiClient` methods until the excision leg, but a member cannot be removed
 * per build variant while the class stays shared. Extensions in a variant
 * source set can — and the call sites (`api.paymentsProvidersList()`) read
 * identically, so the seam costs an import and nothing else.
 */

/** Every registered provider kind — the §4 form's kind select enumerates these
 *  (the shared `fauna-payments` registry the nest validates against). */
fun ApiClient.paymentsKnownKinds(): List<String> = com.fauna.ffi.paymentsKnownKinds()

/** §4 — the author's configured providers (the rows never carry the webhook secret). */
suspend fun ApiClient.paymentsProvidersList(): List<ProviderItem> =
    paymentsClient().providersList().map {
        ProviderItem(
            kind = it.kind,
            tier = it.tier,
            createdAt = it.createdAt,
            lastVerifiedAt = it.lastVerifiedAt,
            lastRejectedAt = it.lastRejectedAt,
            productRef = it.productRef,
        )
    }

/** §4 add — upsert one provider config (kind + webhook-verification secret + entitled tier +
 *  the optional product). The product is sent as shown — empty included — so the saved mapping
 *  is always what the creator last saw (an emptied field clears it; `null` would keep it). */
suspend fun ApiClient.paymentsProvidersSet(
    kind: String,
    webhookSecret: String,
    tier: String,
    product: String,
) {
    paymentsClient().providersSet(kind, webhookSecret, tier, product)
}

/** §4 remove — delete the config for one provider kind (idempotent). */
suspend fun ApiClient.paymentsProvidersRemove(kind: String) {
    paymentsClient().providersRemove(kind)
}

/** §4 — the exact webhook URL to register at [kind]'s provider dashboard, live-previewed
 *  as the kind select changes. Pure local compute (no nest round-trip) — derived from the
 *  same constant the nest builds its ingress route from, so no client hand-assembles the
 *  path. Empty until the session has authenticated (no secret cached yet). */
fun ApiClient.paymentsWebhookUrl(kind: String): String {
    val secretBytes = secret?.let { HexUtil.hexToBytes(it) } ?: return ""
    val actorIdHex = com.fauna.ffi.hexFull(com.fauna.ffi.actorIdFromSecret(secretBytes))
    return com.fauna.ffi.paymentsWebhookUrl(nodeUrl, actorIdHex, kind)
}

/** §4 — the post-checkout redirect to register at [kind]'s provider, built on the creator's
 *  **web-site origin** [siteOrigin] (never the nest URL [paymentsWebhookUrl] uses): the paywall
 *  return door resolves the site owner from the request `Host`. Pure local compute over the
 *  shared `fauna-payments` constants the nest registers the route from. */
fun paymentsReturnUrl(siteOrigin: String, kind: String): String =
    com.fauna.ffi.paymentsReturnUrl(siteOrigin, kind)

/** `subscription-provider-form-return-url-copy-button`'s answer — the shared
 *  `fauna_client_payments::return_url_copy_possibility` over the creator's
 *  web-site origin (`null` with no public web address). */
fun paymentsReturnUrlCopyPossibility(siteOrigin: String?): uniffi.fauna_core.Possibility =
    com.fauna.ffi.paymentsReturnUrlCopyPossibility(siteOrigin)

/** The creator's web-site origin for the §4 return-URL display — the shared
 *  `WebPublishStore` resolution (active custom domain > enabled subdomain) the
 *  `web-settings` page shows, so the two surfaces never disagree. Every build type that takes
 *  this twin also takes `src/noKids`, where the store lives. */
@Singleton
class PaymentsSiteOrigin @Inject constructor(private val store: WebPublishStore) {
    /** `null` until the origin is hydrated, or when the creator has no public web address. */
    val origin: StateFlow<String?> get() = store.origin

    /** Hydrate the origin once (a no-op once resolved or in flight). */
    fun ensure() {
        store.ensureOrigin()
    }
}

/** Redeem a post-payment claim code — binds the entitlement to this actor;
 *  the queued grant lands through Pillar 1's queue like a queued subscribe.
 *
 *  Both redeem doors go through the shared
 *  `PaymentsClient::claims_redeem_across_nests` (`monetization.md` § Pillar 3 →
 *  *Which nest an in-app redeem binds on* → *The doors*): with [authorHomeUrl]
 *  named it relays a signed intent to the creator's home nest; with `null` it is
 *  the plain local redeem, which never reads the author slot. [authorIdHex] is
 *  the creator the code belongs to; `null` (the `subscription-settings` page,
 *  which knows no creator) fills the slot with the redeemer's own id, the
 *  documented convention for the home-less branch. */
suspend fun ApiClient.paymentsClaimsRedeemAcrossNests(
    code: String,
    authorIdHex: String?,
    authorHomeUrl: String?,
): ClaimRedeemResult {
    val secretBytes = secret?.let { HexUtil.hexToBytes(it) }
        ?: throw com.fauna.app.core.ApiException("No secret for claim redeem")
    val authorId = authorIdHex?.let { HexUtil.hexToBytes(it) }
        ?: com.fauna.ffi.actorIdFromSecret(secretBytes)
    val reply = paymentsClient().claimsRedeemAcrossNests(code, secretBytes, authorId, authorHomeUrl)
    return ClaimRedeemResult(tier = reply.tier, queued = reply.queued)
}

/** §5 mint — the author mints a manual claim code for [tier] (no expiry; `provider` is
 *  always `"manual"` on the wire, for a no-API provider already paid out-of-band). */
suspend fun ApiClient.paymentsClaimsMint(tier: String) {
    paymentsClient().claimsMint(tier, null)
}

/** §5 void — the author withdraws one of their own claim codes (a redeemed code's void
 *  also ends its redeemer's entitlement). Idempotent; a code that is gone or was never
 *  theirs answers `fauna.payments.claim_not_found`. */
suspend fun ApiClient.paymentsClaimsVoid(code: String) {
    paymentsClient().claimsVoid(code)
}

/** §5 — the author's own claim codes, newest first; the audit surface for BOTH
 *  manually- and webhook-minted codes. */
suspend fun ApiClient.paymentsClaimsList(): List<ClaimItem> =
    paymentsClient().claimsList().map {
        ClaimItem(
            code = it.code,
            tier = it.tier,
            provider = it.provider,
            validUntil = it.validUntil,
            createdAt = it.createdAt,
            redeemedBy = it.redeemedBy,
            redeemedAt = it.redeemedAt,
            voidedAt = it.voidedAt,
        )
    }

private fun ApiClient.paymentsClient(): com.fauna.ffi.FfiPaymentsClient = nestRpc().payments()
