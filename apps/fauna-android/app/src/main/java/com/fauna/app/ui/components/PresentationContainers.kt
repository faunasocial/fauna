package com.fauna.app.ui.components

import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import com.fauna.app.R
import com.fauna.app.ui.controls.TextButton
import com.fauna.app.ui.util.PageElement
import com.fauna.app.ui.util.Presented
import com.fauna.app.ui.util.PresentationSource
import com.fauna.app.ui.util.presented
import com.fauna.app.ui.util.settingsEntry
import com.fauna.ffi.FfiPlacement
import social.fauna.generated.Ids

// The three generic containers (`docs/goal/ui/README.md` § Offer only what is
// possible → *The three containers*), written once and filled by the seam
// (`ui/util/Presentation.kt`), never by a page. Each paints nothing while it
// is empty, so a page whose elements are all first-tier looks as it did.

/**
 * A page body through the presentation seam: the primary area (the
 * first-tier elements, the page's own disclosures and Settings rows, in
 * declared order), then — on a Settings sub-page, [settingsSurface] its
 * ui.yaml key — that sub-page's Settings entry, then the overflow at the end.
 */
@Composable
fun PresentedBody(
    page: String,
    elements: List<PageElement>,
    modifier: Modifier = Modifier,
    settingsSurface: String? = null,
    resolveSettingsRow: (FfiPlacement) -> PageElement? = { null },
    source: PresentationSource = PresentationSource.App,
) {
    val sorted = presented(page, elements, source)
    Column(modifier) {
        PrimaryArea(sorted.first)
        if (settingsSurface != null) {
            SettingsEntry(settingsSurface, resolveSettingsRow, source)
        }
        PageOverflow(page, sorted.back)
    }
}

/** The primary area: each element painted with its answer's possibility. */
@Composable
fun PrimaryArea(elements: List<Presented>) {
    elements.forEach { it.element.content(it.answer.possibility) }
}

/**
 * The overflow: one toggle (`page-overflow-toggle`, labelled "More", its
 * `state` open | closed) at the end of the page body and, while open, the
 * back-tier elements below it, so opening it moves nothing above it. Closed
 * on every arrival at [page]: its state lives only while the page is
 * composed. Nothing at all while [elements] is empty.
 */
@Composable
fun PageOverflow(page: String, elements: List<Presented>) {
    if (elements.isEmpty()) return
    var open by remember(page) { mutableStateOf(false) }
    TextButton(
        onClick = { open = !open },
        modifier = Modifier
            .testTag(Ids.PAGE_OVERFLOW_TOGGLE)
            .semantics { stateDescription = if (open) "open" else "closed" },
    ) {
        Text(stringResource(R.string.common_more))
    }
    if (open) elements.forEach { it.element.content(it.answer.possibility) }
}

/**
 * The Settings entry of the sub-page whose ui.yaml key is [surface]: every
 * settings-tier row the table aims at it, painted as its own element
 * ([resolve] finds it), keeping its own id. Nothing while no row names it.
 */
@Composable
fun SettingsEntry(
    surface: String,
    resolve: (FfiPlacement) -> PageElement?,
    source: PresentationSource = PresentationSource.App,
) {
    settingsEntry(surface, resolve, source).forEach { it.element.content(it.answer.possibility) }
}
