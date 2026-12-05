package com.fauna.app.ui.util

import androidx.compose.runtime.Composable
import com.fauna.ffi.FfiPlacement
import com.fauna.ffi.placement
import com.fauna.ffi.presentationContainerOn
import com.fauna.ffi.presentationOf
import com.fauna.ffi.settingsRowsOn
import uniffi.fauna_core.Container
import uniffi.fauna_core.Possibility
import uniffi.fauna_core.Presentation
import uniffi.fauna_core.Relevance

// The presentation seam on android (`docs/goal/ui/README.md` § Offer only what
// is possible → *The presentation answer: its type, its seam and the
// containers*). A page declares its elements in ONE list and names no tier;
// the seam asks the shared answer (`Presentation::of` over the placement table
// generated from ui.yaml) for each and sorts them into the three generic
// containers (`ui/components/PresentationContainers.kt`) by the shared reading
// rule `Presentation::container_on`. Nothing here writes a tier, a surface or
// a relevance of its own: tui's `App::presented_with` is the same seam.

/**
 * One element as its page declares it: its ui.yaml [id], its predicate's
 * [possibility] (folded with the offline gate by the page, as today), its own
 * state when it is a switch ([switchOn], read by an element its `shown_when`
 * names on the same page), and how to paint it given its answer's possibility
 * — a blocked element is painted disabled with its reason by its own content,
 * whichever container holds it.
 */
class PageElement(
    val id: String,
    val possibility: Possibility = Possibility.Possible,
    val switchOn: Boolean? = null,
    val content: @Composable (Possibility) -> Unit,
)

/**
 * Where the seam reads its answers. [App] is the production reading — the
 * generated table over UniFFI, at the class the window was last measured at
 * ([WindowLayout], android's one observer — § Navigation model); a test passes
 * fixture rows and answers of the other two tiers, which no page carries today.
 */
class PresentationSource(
    val placementOf: (page: String, id: String) -> FfiPlacement?,
    val answerOf: (page: String, id: String, possibility: Possibility, governed: Relevance) -> Presentation,
    val settingsRowsOf: (surface: String) -> List<FfiPlacement>,
) {
    companion object {
        val App = PresentationSource(
            placementOf = { page, id -> placement(page, id) },
            answerOf = { page, id, possibility, governed ->
                presentationOf(page, id, WindowLayout.current, possibility, governed)
            },
            settingsRowsOf = { surface -> settingsRowsOn(surface, WindowLayout.current) },
        )
    }
}

/** A page's elements in the three containers, each in declared order. */
class PresentedElements(
    /** The primary area: first-tier elements, the page's own disclosures and
     *  its own Settings rows. */
    val first: List<Presented>,
    /** The overflow: back-tier elements on any surface but `disclosure`. */
    val back: List<Presented>,
    /** Settings-tier elements another Settings sub-page paints; the page
     *  itself never paints them. */
    val settings: List<Presented>,
)

/** An element with the answer the seam gave it. */
class Presented(val element: PageElement, val answer: Presentation)

/**
 * `shown_when` read for a switch of the same page, as tui's `relevance_of`:
 * a row naming an element of [declared] that is a switch, and that switch
 * off → hidden; anything else (no governor, a condition, which waits on the
 * shared `condition_holds`) → shown.
 */
fun relevanceOf(row: FfiPlacement?, declared: List<PageElement>): Relevance {
    val governor = row?.shownWhen ?: return Relevance.SHOWN
    val on = declared.firstOrNull { it.id == governor }?.switchOn
    return if (on == false) Relevance.HIDDEN else Relevance.SHOWN
}

/** One element's answer as an element of the ui.yaml page [page]. */
fun presentationOn(
    page: String,
    element: PageElement,
    declared: List<PageElement>,
    source: PresentationSource = PresentationSource.App,
): Presentation = source.answerOf(
    page,
    element.id,
    element.possibility,
    relevanceOf(source.placementOf(page, element.id), declared),
)

/**
 * The seam: [declared] sorted into the three containers by each element's
 * answer and `Presentation::container_on(page)`. An element not placed
 * (absent, or hidden by its switch) is in no list.
 */
fun presented(
    page: String,
    declared: List<PageElement>,
    source: PresentationSource = PresentationSource.App,
): PresentedElements {
    val first = mutableListOf<Presented>()
    val back = mutableListOf<Presented>()
    val settings = mutableListOf<Presented>()
    for (element in declared) {
        val answer = presentationOn(page, element, declared, source)
        when (presentationContainerOn(answer, page)) {
            Container.PRIMARY -> first += Presented(element, answer)
            Container.OVERFLOW -> back += Presented(element, answer)
            Container.SETTINGS_ENTRY -> settings += Presented(element, answer)
            null -> {}
        }
    }
    return PresentedElements(first, back, settings)
}

/**
 * The Settings-entry container's content for the Settings sub-page whose
 * ui.yaml key is [surface]: every row the table aims at it, resolved to its
 * element as its own page declares it ([resolve], `null` when that page is
 * not reachable from here), kept only while its own answer on its own page
 * still names the Settings entry. Each keeps its own id: it is the same
 * control, painted in another container.
 */
fun settingsEntry(
    surface: String,
    resolve: (FfiPlacement) -> PageElement?,
    source: PresentationSource = PresentationSource.App,
): List<Presented> = source.settingsRowsOf(surface).mapNotNull { row ->
    val element = resolve(row) ?: return@mapNotNull null
    val answer = presentationOn(row.page, element, listOf(element), source)
    if (presentationContainerOn(answer, row.page) == Container.SETTINGS_ENTRY) {
        Presented(element, answer)
    } else {
        null
    }
}
