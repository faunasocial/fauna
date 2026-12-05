package com.fauna.app.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import com.fauna.app.R
import com.fauna.app.ui.controls.Dialog
import com.fauna.app.ui.controls.TextButton
import com.fauna.app.ui.util.AutomationAttributePack

/**
 * The explain component (`docs/goal/ui/README.md` § Placement, cost and
 * explanation, rule 8; ui.yaml `components.explain`): rung 4 of the
 * explanation ladder, one shared component on all 7 apps. tui leads it
 * (`App::open_explain` / `App::close_explain`, `apps/fauna-tui/src/app.rs`);
 * this is the android twin of FaunaKit's `.faunaExplained`
 * (`FaunaKit/Core/Explain.swift`).
 *
 * What it is on android:
 * - the explained element publishes the explanation as its `description`
 *   attribute ([explained]) — the read tui answers off `Element::explained`
 *   and Apple off its registry — on the node's `stateDescription`, which
 *   TalkBack reads with no extra gesture;
 * - beside it, an (i) [IconButton] tagged `<element-id>-explain`
 *   ([explainControlId], ui.yaml `id_generation_patterns.explain_controls`),
 *   named `common.explain` for TalkBack, opened by a tap and, being an
 *   ordinary focusable button, by keyboard focus + Enter — never by hover;
 * - while open, a dialog holding `explain-text` (read text, selectable in the
 *   dialog's own window) and `explain-close`; `explain-close`, Esc, back or a
 *   tap outside closes it and the focus is handed back to the (i) control;
 * - its open state is the composable's own, so a page left and arrived at
 *   again starts with it closed.
 *
 * The per-view cap of 3 is the ui.yaml lint's (`just ui-presentation-lint
 * --report explain`), over each node's `explain:` list; only an element that
 * list names takes one.
 */

/** The explain control's id for one explained element: `<element-id>-explain`. */
fun explainControlId(elementId: String): String = "$elementId-explain"

/**
 * Publish [explanation] as the element's `description` attribute. A node that
 * paints a `state` of its own hands it as [state] — packed beside the
 * description ([AutomationAttributePack]), the shape `paintedReason` uses for
 * `reason`; with none the state is packed empty (an empty value reads as not
 * set), so a `state` read never echoes the explanation.
 */
fun Modifier.explained(explanation: String, state: String? = null): Modifier =
    this.semantics {
        stateDescription = AutomationAttributePack.pack(
            "description" to explanation,
            "state" to state.orEmpty(),
        )
    }

/**
 * Put one element behind the explain component: [content] is the element,
 * handed the [Modifier] that publishes the explanation (apply it to the
 * element's own node, beside its `testTag`), and the (i) control
 * [ExplainControl] sits beside it.
 *
 * ```kotlin
 * Explained(elementId, explanation) { m ->
 *     Text(label, modifier = m.testTag(elementId))
 * }
 * ```
 */
@Composable
fun Explained(
    elementId: String,
    explanation: String,
    modifier: Modifier = Modifier,
    content: @Composable RowScope.(Modifier) -> Unit,
) {
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        content(Modifier.explained(explanation))
        ExplainControl(elementId, explanation)
    }
}

/**
 * The (i) control for [elementId] and the dialog it opens. Used on its own
 * only where the element publishes its explanation through [explained] with a
 * state of its own; otherwise [Explained] places both.
 */
@Composable
fun ExplainControl(elementId: String, explanation: String, modifier: Modifier = Modifier) {
    var open by rememberSaveable(elementId) { mutableStateOf(false) }
    // Set by a close, so the focus goes back to the control once the dialog's
    // window is gone; a page's first composition owes nothing.
    var owedFocus by remember { mutableStateOf(false) }
    val control = remember { FocusRequester() }
    val close = {
        if (open) {
            open = false
            owedFocus = true
        }
    }

    IconButton(
        onClick = { open = true },
        modifier = modifier.focusRequester(control).testTag(explainControlId(elementId)),
    ) {
        Icon(
            Icons.Outlined.Info,
            contentDescription = stringResource(R.string.common_explain),
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }

    LaunchedEffect(open, owedFocus) {
        if (!open && owedFocus) {
            owedFocus = false
            runCatching { control.requestFocus() }
        }
    }

    if (open) {
        Dialog(onDismissRequest = close) {
            ExplainPanel(explanation = explanation, close = close)
        }
    }
}

/**
 * The open explanation: `explain-text` and `explain-close`. The focus moves to
 * `explain-close` as it opens (the dialog's cancel action, as on Apple), so a
 * keyboard user is inside the dialog and Esc reaches it; Esc closes it.
 */
@Composable
internal fun ExplainPanel(explanation: String, close: () -> Unit) {
    val closeButton = remember { FocusRequester() }
    // After the dialog's first frame: on its first composition the dialog's
    // window has no laid-out view yet, and a request made then is dropped —
    // `explain-close` stayed unfocused after a tap open (measured under
    // Robolectric: a request at composition never took, one a frame later did).
    LaunchedEffect(Unit) {
        withFrameNanos { }
        runCatching { closeButton.requestFocus() }
    }
    Surface(
        shape = MaterialTheme.shapes.medium,
        tonalElevation = 6.dp,
        modifier = Modifier
            .widthIn(max = 320.dp)
            // On the key's DOWN: the dialog's read-text SelectionContainer
            // (`controls.Dialog`) takes Escape's down for itself, and its up
            // never reaches this panel (measured under Robolectric: Enter's up
            // does, Escape's does not).
            .onPreviewKeyEvent { event ->
                if (event.type == KeyEventType.KeyDown && event.key == Key.Escape) {
                    close()
                    true
                } else {
                    false
                }
            },
    ) {
        Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                explanation,
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.testTag("explain-text"),
            )
            TextButton(
                onClick = close,
                modifier = Modifier
                    .align(Alignment.End)
                    .focusRequester(closeButton)
                    .testTag("explain-close"),
            ) {
                Text(stringResource(R.string.common_close))
            }
        }
    }
}
