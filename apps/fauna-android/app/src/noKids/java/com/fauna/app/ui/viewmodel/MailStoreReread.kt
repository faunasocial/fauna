package com.fauna.app.ui.viewmodel

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.firstOrNull

/**
 * The account-store edge's mail re-read (`mail-settings.md` § Errors & edge
 * cases, *Controls wait for their reads*): a first hydrate refused because the
 * account store had not come up yet (`common.needs_nest`) is read again the
 * moment it does, so waiting alone makes the enable toggle and the landing's
 * mail rows live — never a second visit. [MailSettingsVM] (the page, its
 * healing hydrate) and [MailUsableVM] (the landing's rows) call it with
 * `ApiClient.awaitStoreReadyAfter` — the UniFFI `set_store_ready_listener`
 * edge FaunaKit's `rereadIfUnread` also waits on — as [storeReady]; tui's
 * `App::store_ready_page_ops`, linux's `DataMessage::AccountStoreReady` and
 * web's `rereadAtStoreReady` are the twins. A read still refused after the
 * edge reads again at the store's change notice ([rereadAtStoreChange]).
 *
 * The edge decides when; the machine's LIVE snapshot ([read]) decides whether,
 * so a read that resolved meanwhile is never made twice. Returns `true` when
 * it read. A failed re-read rides the machine's snapshot, as the visit's does.
 * FFI-free, so a unit test drives it with fakes.
 */
internal suspend fun rereadAtStoreReady(
    read: () -> Boolean,
    storeReady: suspend () -> Unit,
    hydrate: suspend () -> Unit,
): Boolean {
    if (read()) return false
    storeReady()
    if (read()) return false
    try {
        hydrate()
    } catch (e: Exception) {
        if (e is CancellationException) throw e
    }
    return true
}

/**
 * The store change notice's mail re-read (`mail-settings.md` § Errors & edge
 * cases, *Controls wait for their reads*): a read still refused after the
 * store-ready edge is read again at each change notice of the store while no
 * read has resolved. Where this app is a plain reader/writer of a store the
 * sync agent hosts, its reads are refused not-ready until the agent's first
 * listing of the fleet scope lands — which can come after the edge's one
 * re-read ([rereadAtStoreReady]), and that landing is a sibling's commit,
 * `ApiClient.storeChangedTick` ([changes]). tui's
 * `App::store_changed_settings_ops` and linux's `account_store_changed` are
 * the twins.
 *
 * Collect it from before the visit's own read ([changes] replays nothing, so
 * a notice landing while that read is refused is otherwise lost). The live
 * snapshot ([read]) decides at every notice, so a resolved read is never read
 * again: the collection ends at the first notice that finds it resolved, or
 * as soon as a re-read resolves it. [reread] runs after each re-read (the
 * page's publish). FFI-free, so a unit test drives it with fakes.
 */
internal suspend fun rereadAtStoreChange(
    read: () -> Boolean,
    changes: Flow<Unit>,
    hydrate: suspend () -> Unit,
    reread: () -> Unit = {},
) {
    if (read()) return
    changes.firstOrNull {
        if (read()) return@firstOrNull true
        try {
            hydrate()
        } catch (e: Exception) {
            if (e is CancellationException) throw e
        }
        reread()
        read()
    }
}
