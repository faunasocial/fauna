package com.fauna.app.ui.viewmodel

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.fauna.app.core.ApiClient
import com.fauna.app.payments.ClaimItem
import com.fauna.app.payments.ProviderItem
import com.fauna.app.payments.paymentsClaimsList
import com.fauna.app.payments.paymentsClaimsMint
import com.fauna.app.payments.paymentsClaimsVoid
import com.fauna.app.payments.paymentsKnownKinds
import com.fauna.app.payments.paymentsProvidersList
import com.fauna.app.payments.paymentsProvidersRemove
import com.fauna.app.payments.paymentsProvidersSet
import com.fauna.app.payments.paymentsWebhookUrl
import com.fauna.ffi.FfiPendingRequest
import com.fauna.ffi.FfiSubscriberEntry
import com.fauna.ffi.FfiTierItem
import dagger.hilt.android.lifecycle.HiltViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.CancellationException
import uniffi.fauna_core.ReadState
import javax.inject.Inject

/**
 * The profile Tiers-tab **SELF** author-management state (subscriptions Slice A —
 * `monetization.md` § Pillar 1 + `profile.md`). Pure glue over the shared
 * `subscriptions_*` FFI (priority #2/#3, no logic here); lifts the linux lead
 * (`apps/fauna-linux/src/views/profile/tiers.rs`). Three sections:
 *
 * - **§1 My tiers** ([tiers]): `subscriptionTiersList`; create
 *   ([createTier], encrypted-mode mint), edit ([updateTier], thin), delete
 *   ([deleteTier]).
 * - **§2 Pending requests** ([requests]): `subscriptionRequestsList`; [approve]
 *   runs the transparent mint+upload (showing [approving]); [reject] is thin.
 * - **§3 Subscribers** ([subscribers]): the [selectedTier]'s roster; [remove]
 *   rotates + re-mints.
 * - **§4 Payment providers** ([providers] — `monetization.md` § Pillar 3):
 *   `paymentsProvidersList`; [setProvider] upserts (kind + webhook secret +
 *   entitled tier), [removeProvider] deletes. The nest owns validation.
 *   [webhookUrl] is a pure local passthrough (no round-trip) for the §4 form's
 *   live URL preview.
 * - **§5 Manual claim codes** ([claims]): `paymentsClaimsList`; [mintClaim]
 *   mints a `"manual"`-provider code for one tier (no expiry).
 *
 * Observer-free: a manual re-read after every mutation (no client-side caching —
 * `feed.md` § Architectural rules). Errors ride [errorMessage] to the page's
 * global banner (the Section wraps it into `LocalAppMessages`).
 */
@HiltViewModel
class ProfileTiersVM @Inject constructor(
    private val api: ApiClient,
    private val siteOriginSource: com.fauna.app.payments.PaymentsSiteOrigin,
) : ViewModel() {

    /** The creator's web-site origin (the base of the §4 return-URL display), `null` while
     *  un-hydrated or when they have no public web address. */
    val siteOrigin: StateFlow<String?> = siteOriginSource.origin

    /** Hydrate [siteOrigin] — called as the §4 form opens. */
    fun ensureSiteOrigin() = siteOriginSource.ensure()

    /** §4 — the live return-URL display for the form's current kind: the shared
     *  `return_url` over the web-site [origin], or `null` with no public web address. */
    fun returnUrl(origin: String?, kind: String): String? =
        origin?.let { com.fauna.app.payments.paymentsReturnUrl(it, kind) }

    /** `subscription-provider-form-return-url-copy-button`'s answer: the shared
     *  `return_url_copy_possibility` over the web-site [origin]. */
    fun returnUrlCopyPossibility(origin: String?): uniffi.fauna_core.Possibility =
        com.fauna.app.payments.paymentsReturnUrlCopyPossibility(origin)


    private val _tiers = MutableStateFlow<List<FfiTierItem>>(emptyList())
    val tiers: StateFlow<List<FfiTierItem>> = _tiers.asStateFlow()

    /**
     * Where the §1 tier read stands — `PENDING` until the tab's first read
     * answers, `FAILED` when it failed before ever answering. A later failure
     * (a mutation's, or a re-read's) leaves an answered list standing. The
     * controls that need a tier (`subscription-claim-mint-button`,
     * `subscription-provider-add-button`) are painted from the shared own-tier
     * answer over it, so an unanswered read never reads as "you have no tier"
     * (`profile.md` § Errors & edge cases, *A tier before what sells it*).
     */
    private val _tiersRead = MutableStateFlow(ReadState.PENDING)
    val tiersRead: StateFlow<ReadState> = _tiersRead.asStateFlow()

    private val _requests = MutableStateFlow<List<FfiPendingRequest>>(emptyList())
    val requests: StateFlow<List<FfiPendingRequest>> = _requests.asStateFlow()

    private val _subscribers = MutableStateFlow<List<FfiSubscriberEntry>>(emptyList())
    val subscribers: StateFlow<List<FfiSubscriberEntry>> = _subscribers.asStateFlow()

    // §4/§5 are typed on the app-owned seam rows, not the FFI records: a
    // store-safe build has no `FfiProviderItem`/`FfiClaimItem` at all, and this
    // shared view model must compile in that flavor
    // (`com.fauna.app.payments.PaymentsRows` owns the why). Both stay empty
    // there — the excised `paymentsProvidersList`/`paymentsClaimsList` twins
    // return `emptyList()`, and the sections that would render them are gated.
    private val _providers = MutableStateFlow<List<ProviderItem>>(emptyList())
    val providers: StateFlow<List<ProviderItem>> = _providers.asStateFlow()

    private val _claims = MutableStateFlow<List<ClaimItem>>(emptyList())
    val claims: StateFlow<List<ClaimItem>> = _claims.asStateFlow()

    /** Index into [tiers] selecting which tier's roster §3 shows (preserved by name). */
    private val _selectedTier = MutableStateFlow(0)
    val selectedTier: StateFlow<Int> = _selectedTier.asStateFlow()

    /** True while an approve mint+upload is in flight (`subscription-request-busy`). */
    private val _approving = MutableStateFlow(false)
    val approving: StateFlow<Boolean> = _approving.asStateFlow()

    /** True while any read/mutation round-trip is in flight (disables controls). */
    private val _working = MutableStateFlow(false)
    val working: StateFlow<Boolean> = _working.asStateFlow()

    val errorMessage = MutableStateFlow<String?>(null)

    /** Read §1 + §2, repopulate the §3 picker, read the selected tier's roster. */
    fun refreshAll() = mutate { /* read-only — reload() does the work */ }

    fun createTier(
        name: String,
        rank: UInt,
        description: String?,
        priceHint: String?,
        paymentUrl: String?,
        autoApprove: Boolean,
        askingPriceSats: ULong? = null,
    ) = mutate {
        api.subscriptionCreateTier(name, rank, description, priceHint, paymentUrl, autoApprove, askingPriceSats)
    }

    fun updateTier(
        name: String,
        rank: UInt?,
        description: String?,
        priceHint: String?,
        paymentUrl: String?,
        autoApprove: Boolean?,
        askingPriceSats: ULong? = null,
    ) = mutate {
        api.subscriptionUpdateTier(name, rank, description, priceHint, paymentUrl, autoApprove, askingPriceSats)
    }

    fun deleteTier(name: String) = mutate { api.subscriptionDeleteTier(name) }

    fun reject(requestId: Long) = mutate { api.subscriptionRejectRequest(requestId) }

    fun remove(tierName: String, subscriberId: ByteArray) =
        mutate { api.subscriptionRemoveSubscriber(tierName, subscriberId) }

    /** §4 — the registered provider kinds the form's kind select enumerates. */
    fun knownProviderKinds(): List<String> = api.paymentsKnownKinds()

    /** §4 add — upsert one provider config (nest-side validation; typed errors). The product
     *  is sent as shown, so an emptied field clears the saved mapping. */
    fun setProvider(kind: String, webhookSecret: String, tier: String, product: String) =
        mutate { api.paymentsProvidersSet(kind, webhookSecret, tier, product) }

    /** §4 remove. */
    fun removeProvider(kind: String) = mutate { api.paymentsProvidersRemove(kind) }

    /** §4 — the live webhook-URL preview for the form's current kind selection. */
    fun webhookUrl(kind: String): String = api.paymentsWebhookUrl(kind)

    /** §5 mint — a manual claim code for [tier]. */
    fun mintClaim(tier: String) = mutate { api.paymentsClaimsMint(tier) }

    /** §5 void — withdraw one of the author's own claim codes. A `claim_not_found`
     *  reply means the list is what is stale (the row is gone or was never theirs),
     *  so the re-read that follows repaints it rather than surfacing an error. */
    fun voidClaim(code: String) = mutate {
        try {
            api.paymentsClaimsVoid(code)
        } catch (e: Exception) {
            if (e.message?.contains("claim_not_found") != true) throw e
        }
    }

    /** §2 approve — special-cased: shows [approving] for the mint's duration. */
    fun approve(request: FfiPendingRequest) {
        viewModelScope.launch {
            errorMessage.value = null
            _approving.value = true
            _working.value = true
            try {
                api.subscriptionApproveRequest(request)
                reload()
            } catch (e: Exception) {
                errorMessage.value = e.message ?: "error"
            } finally {
                _approving.value = false
                _working.value = false
            }
        }
    }

    /** §3 — switch the selected tier and re-read its roster. */
    fun selectTier(index: Int) {
        viewModelScope.launch {
            _selectedTier.value = index
            try {
                refreshRoster()
            } catch (e: Exception) {
                errorMessage.value = e.message ?: "error"
            }
        }
    }

    /** Run a mutation (or a bare read), then re-read §1/§2/§3 and surface failures. */
    private fun mutate(block: suspend () -> Unit) {
        viewModelScope.launch {
            errorMessage.value = null
            _working.value = true
            try {
                block()
                reload()
            } catch (e: Exception) {
                errorMessage.value = e.message ?: "error"
            } finally {
                _working.value = false
            }
        }
    }

    /** Read tiers + requests + providers + claims, preserve the §3 selection by
     *  name, read its roster. */
    private suspend fun reload() {
        val (tiers, requests) = try {
            val tiers = api.subscriptionTiersList()
            val requests = api.subscriptionRequestsList()
            _providers.value = api.paymentsProvidersList()
            _claims.value = api.paymentsClaimsList()
            tiers to requests
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            // Failed before ever answering: say so. An answered list stands.
            if (_tiersRead.value == ReadState.PENDING) _tiersRead.value = ReadState.FAILED
            throw e
        }
        val prevName = _tiers.value.getOrNull(_selectedTier.value)?.name
        _tiers.value = tiers
        _tiersRead.value = ReadState.RESOLVED
        _requests.value = requests
        val restored = tiers.indexOfFirst { it.name == prevName }.takeIf { it >= 0 } ?: 0
        _selectedTier.value = restored
        refreshRoster()
    }

    /** Re-read §3 for the currently-selected tier (empty when there are no tiers). */
    private suspend fun refreshRoster() {
        val name = _tiers.value.getOrNull(_selectedTier.value)?.name
        _subscribers.value = if (name == null) emptyList() else api.subscriptionSubscribersList(name)
    }
}
