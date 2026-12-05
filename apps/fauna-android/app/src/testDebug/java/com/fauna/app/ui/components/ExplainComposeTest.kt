package com.fauna.app.ui.components

import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import com.fauna.app.testing.AutomationSemantics
import com.fauna.app.testing.FaunaRobolectricTestRunner
import com.fauna.app.testing.NodeFacts
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

/**
 * The explain component on android ([Explained], `Explain.kt`;
 * `docs/goal/ui/README.md` § Placement, cost and explanation, rule 8) — the
 * android pin of tui's `walk::the_explain_component_opens_and_closes_by_keyboard`
 * and FaunaKit's `ExplainComponentTests`.
 *
 * Unit-level by design: no page explains anything yet (each moves behind it in
 * its page's placement pass), so the component is driven on a probe element.
 * The press, focus + Enter, close and focus-back journey on the real app lands
 * with the first page whose explanation moves (ui.yaml `components.explain`).
 */
@OptIn(ExperimentalTestApi::class)
@RunWith(FaunaRobolectricTestRunner::class)
@Config(sdk = [34])
class ExplainComposeTest {

    @get:Rule
    val rule = createComposeRule()

    private val explanation = "What this button does, behind the explain component"
    private val probe = "explain-probe-button"
    private val control = "explain-probe-button-explain"

    private fun setProbe(withBare: Boolean = false) {
        rule.setContent {
            ReadTextRoot {
                Explained(probe, explanation) { m ->
                    Text("Probe", modifier = m.testTag(probe))
                }
                if (withBare) Text("Bare", modifier = Modifier.testTag("bare-probe"))
            }
        }
    }

    private fun assertClosed() {
        rule.onNodeWithTag("explain-text").assertDoesNotExist()
        rule.onNodeWithTag("explain-close").assertDoesNotExist()
    }

    private fun assertOpen() {
        rule.onNodeWithTag("explain-text").assertTextEquals(explanation)
        rule.onNodeWithTag("explain-close").assertExists()
    }

    @Test
    fun theControlIdFollowsTheApprovedPattern() {
        assertEquals("feed-compose-button-explain", explainControlId("feed-compose-button"))
    }

    @Test
    fun closedUntilATapOpensIt() {
        setProbe()
        assertClosed()
        rule.onNodeWithTag(control).performClick()
        assertOpen()
    }

    @Test
    fun keyboardFocusAndEnterOpensIt() {
        setProbe()
        rule.onNodeWithTag(control).requestFocus()
        rule.onNodeWithTag(control).assertIsFocused()
        rule.onNodeWithTag(control).performKeyInput { pressKey(Key.Enter) }
        assertOpen()
    }

    @Test
    fun explainCloseClosesItAndHandsTheFocusBack() {
        setProbe()
        rule.onNodeWithTag(control).performClick()
        rule.onNodeWithTag("explain-close").performClick()
        rule.waitForIdle()
        assertClosed()
        rule.onNodeWithTag(control).assertIsFocused()
    }

    @Test
    fun escClosesItLikeExplainCloseAndHandsTheFocusBack() {
        setProbe()
        rule.onNodeWithTag(control).performClick()
        rule.waitForIdle()
        // Opening moves the focus into the dialog, onto its cancel action.
        rule.onNodeWithTag("explain-close").assertIsFocused()
        rule.onNodeWithTag("explain-close").performKeyInput { pressKey(Key.Escape) }
        rule.waitForIdle()
        assertClosed()
        rule.onNodeWithTag(control).assertIsFocused()
    }

    @Test
    fun theControlIsNamedForTheScreenReaderByTheSharedString() {
        setProbe()
        // `common.explain` ("More about this"), the string every app names it by.
        rule.onNodeWithContentDescription("More about this").assertExists()
    }

    @Test
    fun theExplanationIsTheElementsDescriptionAndABareElementHasNone() {
        setProbe(withBare = true)
        val painted = rule.onNodeWithTag(probe).fetchSemanticsNode()
            .config.getOrNull(SemanticsProperties.StateDescription)
        // What the bridge's `GET /element/attr` answers for `description` and `state`.
        val facts = NodeFacts(
            resourceName = probe,
            text = "Probe",
            stateDescription = painted,
            className = "android.view.View",
            isCheckable = false,
            isChecked = false,
            isEnabled = true,
            isClickable = false,
            isEditable = false,
        )
        assertEquals(explanation, AutomationSemantics.attrValue(facts, "description"))
        assertEquals(null, AutomationSemantics.attrValue(facts, "state"))

        // The non-vacuity twin: an element no explain component wraps carries
        // no description and no control.
        val bare = rule.onNodeWithTag("bare-probe").fetchSemanticsNode()
            .config.getOrNull(SemanticsProperties.StateDescription)
        assertEquals(null, bare)
        rule.onNodeWithTag("bare-probe-explain").assertDoesNotExist()
    }
}
