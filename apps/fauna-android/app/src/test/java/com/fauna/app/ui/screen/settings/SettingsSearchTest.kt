package com.fauna.app.ui.screen.settings

import androidx.compose.material3.Switch
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import com.fauna.app.testing.FaunaRobolectricTestRunner
import com.fauna.ffi.SettingsSearchHit
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import social.fauna.generated.Ids
import uniffi.fauna_core.Possibility

/**
 * Settings search on android (`docs/goal/ui/settings.md` § Layout & flow item
 * 0): the field, the result rows, and the landing a result owes its setting —
 * in view, highlighted, focused where the platform grants it, and reported as
 * `focused_element` (`SettingsSearchFocus.focused`) until the sub-page leaves.
 * FFI-free: the shared match is passed in as a fake, so no host `.so` is
 * needed; the match itself is pinned in `libs/fauna-client-settings-search`.
 */
@RunWith(FaunaRobolectricTestRunner::class)
@Config(sdk = [34])
class SettingsSearchTest {

    @get:Rule
    val composeTestRule = createComposeRule()

    private val target = Ids.PERSONALIZATION_SHARE_SIGNALS_TOGGLE
    private val hit = SettingsSearchHit(
        nav = "personalization",
        element = target,
        label = "Share anonymous engagement signals",
        pageTitle = "Personalization",
    )

    private fun fakeSearch(query: String): List<SettingsSearchHit> =
        if ("engagement" in query) listOf(hit) else emptyList()

    @Before
    fun fresh() = SettingsSearchFocus.reset()

    @After
    fun clean() = SettingsSearchFocus.reset()

    /** A two-page host: the landing with the search, and the sub-page the hit opens. */
    private fun setHost(): () -> Unit {
        var leave: () -> Unit = {}
        composeTestRule.setContent {
            var route by remember { mutableStateOf("settings") }
            leave = { route = "settings" }
            if (route == "settings") {
                SettingsSearch(search = ::fakeSearch, open = { route = it })
            } else {
                assertEquals("settings/personalization", route)
                Switch(
                    checked = false,
                    onCheckedChange = {},
                    modifier = Modifier.testTag(target).settingsSearchTarget(target),
                )
            }
        }
        return { leave() }
    }

    private val highlighted = SemanticsMatcher.expectValue(SettingsSearchHighlighted, true)
    private val notHighlighted = SemanticsMatcher.expectValue(SettingsSearchHighlighted, false)

    @Test
    fun `a query matching the label lists the setting as row 0 with its nav and target`() {
        setHost()
        composeTestRule.onNodeWithTag(Ids.SETTINGS_SEARCH_INPUT).performTextInput("engagement signals")
        val rows = composeTestRule.onAllNodesWithTag(Ids.SETTINGS_SEARCH_RESULT)
        rows.assertCountEquals(1)
        val state = rows[0].fetchSemanticsNode().config[SemanticsProperties.StateDescription]
        assertEquals("nav=personalization;target=$target", state)
        composeTestRule.onNodeWithTag(Ids.SETTINGS_SEARCH_EMPTY).assertDoesNotExist()
    }

    @Test
    fun `a query matching nothing says so and lists no row`() {
        setHost()
        composeTestRule.onNodeWithTag(Ids.SETTINGS_SEARCH_INPUT).performTextInput("zzqqxxnothing")
        composeTestRule.onNodeWithTag(Ids.SETTINGS_SEARCH_EMPTY).assertExists()
        composeTestRule.onAllNodesWithTag(Ids.SETTINGS_SEARCH_RESULT).assertCountEquals(0)
    }

    @Test
    fun `opening the result lands on the setting - highlighted, focused, reported, until the page leaves`() {
        val leave = setHost()
        composeTestRule.onNodeWithTag(Ids.SETTINGS_SEARCH_INPUT).performTextInput("engagement signals")
        // Let the query's results compose before the clock is held.
        composeTestRule.onAllNodesWithTag(Ids.SETTINGS_SEARCH_RESULT).assertCountEquals(1)
        composeTestRule.mainClock.autoAdvance = false
        composeTestRule.onAllNodesWithTag(Ids.SETTINGS_SEARCH_RESULT)[0].performClick()
        repeat(5) { composeTestRule.mainClock.advanceTimeByFrame() }

        composeTestRule.onNodeWithTag(Ids.SETTINGS_SEARCH_INPUT).assertDoesNotExist()
        composeTestRule.onNodeWithTag(target).assert(highlighted)
        composeTestRule.onNodeWithTag(target).assertIsFocused()
        assertEquals(target, SettingsSearchFocus.focused)
        assertNull("the landing settles the debt", SettingsSearchFocus.owed)

        // The highlight is brief; the landing's report outlives it.
        composeTestRule.mainClock.advanceTimeBy(SETTINGS_SEARCH_HIGHLIGHT_MS + 100)
        composeTestRule.onNodeWithTag(target).assert(notHighlighted)
        assertEquals(target, SettingsSearchFocus.focused)

        // The sub-page leaves: the report goes with it.
        composeTestRule.mainClock.autoAdvance = true
        leave()
        composeTestRule.waitForIdle()
        assertNull(SettingsSearchFocus.focused)
    }

    @Test
    fun `a disabled target takes no landing until it is enabled`() {
        var enabled by mutableStateOf(false)
        SettingsSearchFocus.owe(target)
        composeTestRule.setContent {
            Switch(
                checked = false,
                onCheckedChange = {},
                enabled = enabled,
                modifier = Modifier.testTag(target).settingsSearchTarget(target, enabled = enabled),
            )
        }
        composeTestRule.waitForIdle()
        assertNull(SettingsSearchFocus.focused)
        assertEquals(target, SettingsSearchFocus.owed)
        enabled = true
        composeTestRule.waitForIdle()
        assertEquals(target, SettingsSearchFocus.focused)
    }

    @Test
    fun `the offered navs follow the landing rows' gates`() {
        val full = offeredSettingsNavs(kids = false, mailUsable = Possibility.Possible)
        assertTrue("status" in full && "personalization" in full && "mail-aliases" in full)
        val kids = offeredSettingsNavs(kids = true, mailUsable = Possibility.Absent)
        assertTrue("status" in kids)
        assertTrue("personalization" !in kids && "mail-settings" !in kids && "mail-aliases" !in kids)
        assertEquals("settings/subscriptions", settingsSearchRoute("subscription-settings"))
        assertEquals("settings/personalization", settingsSearchRoute("personalization"))
    }
}
