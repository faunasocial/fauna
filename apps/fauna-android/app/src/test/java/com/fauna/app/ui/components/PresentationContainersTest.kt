package com.fauna.app.ui.components

import androidx.compose.material3.Text
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import com.fauna.app.testing.FaunaRobolectricTestRunner
import com.fauna.app.ui.util.PageElement
import com.fauna.app.ui.util.PresentationSource
import com.fauna.app.ui.util.presented
import com.fauna.ffi.FfiPlacement
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import social.fauna.generated.Ids
import uniffi.fauna_core.Possibility
import uniffi.fauna_core.Presentation
import uniffi.fauna_core.Tier
import uniffi.fauna_core.TierByClass

/**
 * The presentation seam and its three generic containers on android
 * (`docs/goal/ui/README.md` § Offer only what is possible → *The three
 * containers*), over fixture answers of the two tiers no page carries today:
 * a first-tier element stays in the primary area; a back-tier one on
 * `overflow` appears only once the toggle is opened, below it; a back-tier
 * one on `disclosure` stays primary; a settings-tier one naming another
 * sub-page is off its page and on that sub-page's entry; an element whose
 * switch is off is painted nowhere. The ruling itself is the shared
 * `presentation_container_on`, called for real.
 */
@RunWith(FaunaRobolectricTestRunner::class)
@Config(sdk = [34])
class PresentationContainersTest {

    @get:Rule
    val composeTestRule = createComposeRule()

    private val page = "notifications"
    private val subPage = "settings-notifications"

    private val fixture: Map<String, Pair<Tier, String>> = mapOf(
        "fx-first" to (Tier.FIRST to "page"),
        "fx-back-overflow" to (Tier.BACK to "overflow"),
        "fx-back-disclosure" to (Tier.BACK to "disclosure"),
        "fx-settings-elsewhere" to (Tier.SETTINGS to subPage),
        "fx-governed" to (Tier.FIRST to "page"),
        "fx-switch" to (Tier.FIRST to "page"),
    )

    private fun row(id: String, shownWhen: String? = null): FfiPlacement {
        val (tier, surface) = fixture.getValue(id)
        return FfiPlacement(page, id, TierByClass(tier, tier, tier, tier), surface, shownWhen, null)
    }

    private val source = PresentationSource(
        placementOf = { _, id -> if (id == "fx-governed") row(id, shownWhen = "fx-switch") else null },
        answerOf = { _, id, possibility, governed ->
            val (tier, surface) = fixture[id] ?: (Tier.FIRST to "page")
            Presentation(possibility, governed, tier, surface)
        },
        settingsRowsOf = { surface -> if (surface == subPage) listOf(row("fx-settings-elsewhere")) else emptyList() },
    )

    private fun element(id: String, switchOn: Boolean? = null) =
        PageElement(id, switchOn = switchOn) { Text(id, Modifier.testTag(id)) }

    private val declared = listOf(
        element("fx-first"),
        element("fx-back-overflow"),
        element("fx-back-disclosure"),
        element("fx-settings-elsewhere"),
        element("fx-switch", switchOn = false),
        element("fx-governed"),
    )

    @Test
    fun theSeamSortsByTheSharedRuling() {
        val sorted = presented(page, declared, source)
        assertEquals(listOf("fx-first", "fx-back-disclosure", "fx-switch"), sorted.first.map { it.element.id })
        assertEquals(listOf("fx-back-overflow"), sorted.back.map { it.element.id })
        assertEquals(listOf("fx-settings-elsewhere"), sorted.settings.map { it.element.id })
    }

    @Test
    fun theOverflowRevealsBackElementsOnlyWhenOpen() {
        composeTestRule.setContent { PresentedBody(page, declared, source = source) }
        composeTestRule.onNodeWithTag("fx-first").assertIsDisplayed()
        composeTestRule.onNodeWithTag("fx-back-disclosure").assertIsDisplayed()
        composeTestRule.onNodeWithTag("fx-back-overflow").assertDoesNotExist()
        composeTestRule.onNodeWithTag("fx-settings-elsewhere").assertDoesNotExist()
        composeTestRule.onNodeWithTag("fx-governed").assertDoesNotExist()

        val toggle = composeTestRule.onNodeWithTag(Ids.PAGE_OVERFLOW_TOGGLE)
        toggle.assert(state("closed"))
        toggle.performClick()
        toggle.assert(state("open"))
        composeTestRule.onNodeWithTag("fx-back-overflow").assertIsDisplayed()
    }

    @Test
    fun aSettingsTierElementIsPaintedOnTheSubPageItNames() {
        composeTestRule.setContent {
            PresentedBody(
                subPage,
                emptyList(),
                settingsSurface = subPage,
                resolveSettingsRow = { r -> declared.firstOrNull { it.id == r.id } },
                source = source,
            )
        }
        composeTestRule.onNodeWithTag("fx-settings-elsewhere").assertIsDisplayed()
        composeTestRule.onNodeWithTag(Ids.PAGE_OVERFLOW_TOGGLE).assertDoesNotExist()
    }

    @Test
    fun aFirstTierOnlyPagePaintsNoContainerChrome() {
        composeTestRule.setContent {
            PresentedBody(page, listOf(element("fx-first")), settingsSurface = subPage + "-none", source = source)
        }
        composeTestRule.onNodeWithTag("fx-first").assertIsDisplayed()
        composeTestRule.onNodeWithTag(Ids.PAGE_OVERFLOW_TOGGLE).assertDoesNotExist()
    }

    private fun state(value: String) =
        SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, value)
}
