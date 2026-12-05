package com.fauna.app.ui.screen.settings

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import com.fauna.app.ui.controls.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.SemanticsPropertyKey
import androidx.compose.ui.semantics.SemanticsPropertyReceiver
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import com.fauna.app.BuildConfig
import com.fauna.app.R
import com.fauna.app.ui.util.AutomationAttributePack
import com.fauna.app.ui.util.isShown
import com.fauna.ffi.SettingsSearchHit
import kotlinx.coroutines.delay
import social.fauna.generated.Ids
import uniffi.fauna_core.Possibility

// Settings search on the Settings landing — the home of the long tail
// (`docs/goal/ui/README.md` § Placement, cost and explanation, rule 9;
// `docs/goal/ui/settings.md` § Layout & flow item 0). The index and the match
// are shared Rust (`fauna_client_settings_search`, through the UniFFI
// `settingsSearch(query, offeredNavs)`): this file only paints the field and
// its results, turns a result into a navigation, and lands the setting. The
// tui lead is `apps/fauna-tui/src/settings/search.rs`, the Apple twin
// `FaunaKit/Views/SettingsSearchView.swift` — this file mirrors the latter's
// shape (`SettingsSearchFocus`, `settingsSearchTarget`) one for one.

/**
 * The landing a Settings-search result owes its setting, and the setting that
 * holds it now.
 *
 * A result opens its sub-page by navigation, and the sub-page may paint the
 * setting only once a read answers, or disabled until then — and a disabled
 * control can be acted on by nobody. So the landing is OWED, not given: it
 * lands the first time the target is composed and enabled
 * ([settingsSearchTarget]), and the debt is dropped once it lands, or once a
 * newer one replaces it.
 *
 * The landing is not the keyboard focus alone (`settings.md` § Layout & flow
 * item 0): the setting is brought into view and marked with a brief highlight
 * at every landing, and takes the focus where the platform grants it — so the
 * debt settles when the setting LANDS, never waiting on a focus that may never
 * come, and the focus is asked for, never forced.
 *
 * [focused] is the element id the latest result landed on, or that holds the
 * focus now, among the settings that carry [settingsSearchTarget] — published
 * as the e2e state snapshot's `focused_element` (the driver's
 * `focused_element()` read), until the focus moves on, another landing replaces
 * it or the sub-page leaves.
 */
object SettingsSearchFocus {
    /** The element id a result opened, until it lands. */
    var owed: String? by mutableStateOf(null)
        private set

    /** The element id landed on or holding the focus now, or `null`. */
    var focused: String? by mutableStateOf(null)
        private set

    /** Whether [focused] holds the focus, not only a landing — a landing the
     *  platform gave no focus is not lost by a focus change it never took
     *  part in. */
    private var keyHeld = false

    /** Owe the landing to [target] (`null` for a page hit); a newer debt
     *  replaces an older one. */
    fun owe(target: String?) {
        owed = target
    }

    /** Whether the setting [id], painted with [enabled], should land now. */
    fun shouldTake(id: String, enabled: Boolean): Boolean = enabled && owed == id

    /** The owed setting [id] landed: in view and marked, whether or not the
     *  focus followed. Settles the debt. */
    fun land(id: String) {
        if (focused != id) keyHeld = false
        focused = id
        if (owed == id) owed = null
    }

    /** The setting [id] gained or lost the focus. Gaining it settles a debt
     *  owed to it; losing it clears it only when it held it. */
    fun report(id: String, isFocused: Boolean) {
        if (isFocused) {
            focused = id
            keyHeld = true
            if (owed == id) owed = null
        } else if (focused == id && keyHeld) {
            focused = null
            keyHeld = false
        }
    }

    /** The setting [id] left the screen: neither its landing nor its focus
     *  stands any more. */
    fun leave(id: String) {
        if (focused == id) {
            focused = null
            keyHeld = false
        }
    }

    /** Forget everything — a test's fresh start. */
    internal fun reset() {
        owed = null
        focused = null
        keyHeld = false
    }
}

/** How long the landing highlight stays, in ms — FaunaKit's 1.5 s. */
internal const val SETTINGS_SEARCH_HIGHLIGHT_MS = 1_500L

/**
 * Whether the landing highlight is painted on a node — a semantics property
 * the Robolectric pin reads; it never reaches the accessibility tree, so it
 * cannot shadow the node's own automation attributes.
 */
val SettingsSearchHighlighted = SemanticsPropertyKey<Boolean>("SettingsSearchHighlighted")
private var SemanticsPropertyReceiver.settingsSearchHighlighted by SettingsSearchHighlighted

/**
 * Mark a settings control as a Settings-search target: once composed and
 * [enabled] it lands the result that owes it — brought into view, marked with a
 * brief highlight, and given the focus where the platform grants it — and
 * reports its landing and focus to [SettingsSearchFocus]. Applied on the
 * control's own modifier, after its `testTag(id)` and before the control's own
 * focusable (a `Switch`'s toggleable, a text field's input), with the same id
 * and the same enabled answer the control paints with.
 */
@OptIn(ExperimentalFoundationApi::class)
fun Modifier.settingsSearchTarget(id: String, enabled: Boolean = true): Modifier = composed {
    val focus = SettingsSearchFocus
    val requester = remember { FocusRequester() }
    val relocation = remember { BringIntoViewRequester() }
    var highlighted by remember { mutableStateOf(false) }
    var landing by remember { mutableIntStateOf(0) }
    val owed = focus.owed

    LaunchedEffect(owed, enabled) {
        if (!focus.shouldTake(id, enabled)) return@LaunchedEffect
        // Land at once — the debt settled, marked, in view — and ask for the
        // focus besides; where the platform refuses it, nothing is forced
        // (`settings.md` § Layout & flow item 0).
        focus.land(id)
        landing += 1
        highlighted = true
        runCatching { requester.requestFocus() }
        runCatching { relocation.bringIntoView() }
    }
    LaunchedEffect(landing) {
        if (landing == 0) return@LaunchedEffect
        delay(SETTINGS_SEARCH_HIGHLIGHT_MS)
        highlighted = false
    }
    DisposableEffect(id) { onDispose { focus.leave(id) } }

    val tint = MaterialTheme.colorScheme.primary.copy(alpha = 0.18f)
    this
        .semantics { settingsSearchHighlighted = highlighted }
        .bringIntoViewRequester(relocation)
        .let { if (highlighted) it.background(tint, RoundedCornerShape(6.dp)) else it }
        .onFocusChanged { focus.report(id, it.isFocused) }
        .focusRequester(requester)
}

/**
 * The nav slugs a Settings search may open on android: the sub-pages the
 * landing's rows show, by the same gates the rows are painted from
 * ([SettingsScreen]), so a result never opens a page this person cannot reach
 * here (README § Offer only what is possible). Status is always offered. A row
 * the landing gains or loses is added or dropped here in the same change.
 */
internal fun offeredSettingsNavs(kids: Boolean = BuildConfig.KIDS, mailUsable: Possibility): List<String> = buildList {
    add("status")
    add("account")
    add("member-review")
    add("privacy")
    add("muted-words")
    if (!kids) add("personalization")
    add("encryption")
    add("devices")
    add("sessions")
    add("folders")
    add("nests")
    add("task-delegation")
    if (!kids) {
        add("connected-apps")
        add("mail-settings")
    }
    if (mailUsable.isShown) MAIL_SUBPAGE_ROWS.forEach { add(it.key) }
    if (!kids) {
        add("archive-import")
        add("atproto")
        add("web")
        add("subscription-settings")
    }
    add("logs")
}

/** android's route for a Settings-search nav slug — `settings/<nav>`, but for
 *  the one sub-page whose route kept a shorter spelling (the agent's
 *  `NavRouteResolver` carries the same override). */
internal fun settingsSearchRoute(nav: String): String = when (nav) {
    "subscription-settings" -> "settings/subscriptions"
    else -> "settings/$nav"
}

/**
 * The search field and its results, first on the Settings landing. [search] is
 * the shared match over the offered sub-pages (production:
 * `settingsSearch(query, offeredSettingsNavs(…))`); [open] is the shell's
 * navigation to a route.
 */
@Composable
fun SettingsSearch(
    search: (String) -> List<SettingsSearchHit>,
    open: (route: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    var query by rememberSaveable { mutableStateOf("") }
    val blank = query.isBlank()
    // A result carries its target (nav slug + element id), never a position,
    // so a keystroke between paint and press cannot misdirect it.
    fun activate(hit: SettingsSearchHit) {
        query = ""
        SettingsSearchFocus.owe(hit.element)
        open(settingsSearchRoute(hit.nav))
    }
    Column(modifier = modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp)) {
        OutlinedTextField(
            value = query,
            onValueChange = { query = it },
            label = { Text(stringResource(R.string.settings_search_label)) },
            singleLine = true,
            modifier = Modifier.fillMaxWidth().testTag(Ids.SETTINGS_SEARCH_INPUT),
        )
        if (!blank) {
            val hits = remember(query, search) { search(query) }
            if (hits.isEmpty()) {
                Text(
                    stringResource(R.string.settings_search_empty),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(vertical = 8.dp).testTag(Ids.SETTINGS_SEARCH_EMPTY),
                )
            } else {
                for (hit in hits) {
                    ListItem(
                        headlineContent = { Text(hit.label) },
                        trailingContent = hit.element?.let {
                            {
                                Text(
                                    hit.pageTitle,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        },
                        modifier = Modifier
                            .testTag(Ids.SETTINGS_SEARCH_RESULT)
                            .semantics {
                                stateDescription = AutomationAttributePack.pack(
                                    "nav" to hit.nav,
                                    "target" to hit.element.orEmpty(),
                                )
                            }
                            .clickable { activate(hit) },
                    )
                }
            }
        }
    }
}
