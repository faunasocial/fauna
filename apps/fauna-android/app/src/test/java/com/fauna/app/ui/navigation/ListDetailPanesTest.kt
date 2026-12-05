package com.fauna.app.ui.navigation

import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.navigation.NavHostController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.rememberNavController
import com.fauna.app.testing.FaunaRobolectricTestRunner
import com.fauna.app.ui.screen.conversations.openConversation
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import uniffi.fauna_core.LayoutClass

/**
 * The page shape per class and the selection across a class change
 * (`docs/goal/ui/README.md` § Navigation model → *Page shape per class*):
 * compact is one pane over the push stack, medium and wider paint the list
 * beside the detail, and the selection — the route — survives every class
 * change. Drives the shipped [ListDetailPanes] and the list's real
 * [openConversation] edge over the shipped route strings, with stand-in
 * bodies for the screens (as [ConversationsPushStackReEntryTest] does).
 */
@RunWith(FaunaRobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w1280dp-h900dp")
class ListDetailPanesTest {

    @get:Rule
    val composeTestRule = createComposeRule()

    private var layoutClass by mutableStateOf(LayoutClass.COMPACT)
    private lateinit var nav: NavHostController
    private var listBesideDetail: Boolean? = null

    private fun render() {
        composeTestRule.setContent {
            nav = rememberNavController()
            NavHost(nav, "conversations") {
                composable("conversations") {
                    ListDetailPanes(layoutClass, list = { ListBody() }, detail = null)
                }
                composable("conversation/{threadId}") { entry ->
                    val threadId = entry.arguments?.getString("threadId")
                    ListDetailPanes(
                        layoutClass,
                        list = { ListBody() },
                        detail = { Text("thread $threadId") },
                        detailOwnsErrors = true,
                    )
                }
            }
        }
        composeTestRule.waitForIdle()
    }

    @androidx.compose.runtime.Composable
    private fun ListBody() {
        listBesideDetail = LocalListBesideDetail.current
        Text("the list")
    }

    private fun open(threadId: String) {
        composeTestRule.runOnUiThread { nav.openConversation(threadId) }
        composeTestRule.waitForIdle()
    }

    private fun resize(to: LayoutClass) {
        composeTestRule.runOnUiThread { layoutClass = to }
        composeTestRule.waitForIdle()
    }

    private fun shows(text: String) = composeTestRule.onNodeWithText(text).assertIsDisplayed()
    private fun hides(text: String) = composeTestRule.onNodeWithText(text).assertDoesNotExist()

    @Test
    fun `widening a compact window that shows a detail gives list and that detail`() {
        render()
        open("7")
        shows("thread 7")
        hides("the list")

        resize(LayoutClass.MEDIUM)
        shows("the list")
        shows("thread 7")
        assertEquals(true, listBesideDetail)

        resize(LayoutClass.LARGE)
        shows("the list")
        shows("thread 7")
    }

    @Test
    fun `narrowing a window with a selection gives the detail with back to the list`() {
        render()
        resize(LayoutClass.EXPANDED)
        shows("the list")
        assertEquals(false, listBesideDetail)
        open("9")
        shows("thread 9")

        resize(LayoutClass.COMPACT)
        shows("thread 9")
        hides("the list")

        composeTestRule.runOnUiThread { nav.popBackStack() }
        composeTestRule.waitForIdle()
        shows("the list")
    }

    @Test
    fun `picking another row beside a detail swaps it, and back returns to the list`() {
        render()
        resize(LayoutClass.MEDIUM)
        open("1")
        open("2")
        shows("thread 2")
        hides("thread 1")

        composeTestRule.runOnUiThread { nav.popBackStack() }
        composeTestRule.waitForIdle()
        assertEquals("conversations", nav.currentBackStackEntry?.destination?.route)
    }
}
