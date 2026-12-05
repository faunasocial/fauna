package com.fauna.app.ui.navigation

import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Email
import androidx.compose.material.icons.filled.Person
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.fauna.app.testing.FaunaRobolectricTestRunner
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import uniffi.fauna_core.LayoutClass

/**
 * The navigation shape per class (`docs/goal/ui/README.md` § Navigation model
 * → *Navigation shape per class*): the drawer behind a menu button at
 * compact (android's declared hub), an icon rail at medium, a labelled
 * sidebar at expanded and large — each destination `{route}-tab` in every
 * shape, crossing the same edge.
 */
@RunWith(FaunaRobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w1280dp-h900dp")
class AdaptiveShellTest {

    @get:Rule
    val composeTestRule = createComposeRule()

    private val entries = listOf(
        NavEntry("conversations", "Conversations", Icons.Default.Email),
        NavEntry("contacts", "Contacts", Icons.Default.Person),
        NavEntry("settings", "Settings", Icons.Default.Settings),
    )

    private var selected by mutableStateOf<String?>("conversations")

    private fun render(layoutClass: LayoutClass) {
        composeTestRule.setContent {
            AdaptiveShell(
                layoutClass = layoutClass,
                entries = entries,
                selectedRoute = selected,
                onSelect = { selected = it },
                drawerState = rememberDrawerState(DrawerValue.Closed),
                onDrawerSelect = {},
            ) { showsMenuButton -> Text(if (showsMenuButton) "page with menu" else "page") }
        }
        composeTestRule.waitForIdle()
    }

    @Test
    fun `compact keeps the drawer behind the menu button`() {
        render(LayoutClass.COMPACT)
        composeTestRule.onNodeWithText("page with menu").assertIsDisplayed()
        composeTestRule.assertNoneDisplayed("contacts-tab")
    }

    @Test
    fun `medium paints an icon rail with no labels and no menu button`() {
        render(LayoutClass.MEDIUM)
        composeTestRule.onNodeWithText("page").assertIsDisplayed()
        composeTestRule.onNodeWithTag("contacts-tab").assertIsDisplayed()
        composeTestRule.onNodeWithText("Contacts").assertDoesNotExist()
        composeTestRule.onNodeWithTag("contacts-tab").performClick()
        composeTestRule.runOnIdle { assertEquals("contacts", selected) }
    }

    @Test
    fun `expanded paints a labelled sidebar`() {
        render(LayoutClass.EXPANDED)
        composeTestRule.onNodeWithText("page").assertIsDisplayed()
        composeTestRule.onNodeWithText("Contacts").assertIsDisplayed()
        composeTestRule.onNodeWithTag("settings-tab").performClick()
        composeTestRule.runOnIdle { assertEquals("settings", selected) }
    }

    @Test
    fun `large paints the same labelled sidebar`() {
        render(LayoutClass.LARGE)
        composeTestRule.onNodeWithText("Settings").assertIsDisplayed()
        composeTestRule.onNodeWithText("page").assertIsDisplayed()
    }
}

/** A closed modal drawer's sheet is composed off-screen: no node with [tag] is displayed. */
private fun androidx.compose.ui.test.junit4.ComposeContentTestRule.assertNoneDisplayed(tag: String) {
    val nodes = onAllNodesWithTag(tag)
    val count = nodes.fetchSemanticsNodes().size
    for (i in 0 until count) {
        assertEquals("$tag node $i is displayed", true, runCatching { nodes[i].assertIsDisplayed() }.isFailure)
    }
}
