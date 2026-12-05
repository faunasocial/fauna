package com.fauna.app.ui.screen.onboarding

import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import com.fauna.app.testing.FaunaRobolectricTestRunner
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import uniffi.fauna_core.Possibility

/**
 * The nest-retire running state's Retry, force-server and Back painted from the
 * machine's shared answers (`NestRetireMachine::{retry,force_server,back}_possibility`,
 * `docs/goal/ui/README.md` § Offer only what is possible, rule 6): absent → not
 * composed, possible → offered and pressable. Seeded answers, no FFI.
 */
@RunWith(FaunaRobolectricTestRunner::class)
@Config(sdk = [34])
class RetireRunControlsTest {

    @get:Rule
    val composeTestRule = createComposeRule()

    private fun render(
        retry: Possibility,
        forceServer: Possibility,
        back: Possibility,
        onRetry: () -> Unit = {},
    ) = composeTestRule.setContent {
        // A Column: the test root stacks bare siblings on top of each other.
        androidx.compose.foundation.layout.Column {
            RetireRunControls(retry, forceServer, back, onRetry = onRetry, onForceServer = {}, onBack = {})
        }
    }

    @Test
    fun aRunInFlightOffersNothing() {
        render(Possibility.Absent, Possibility.Absent, Possibility.Absent)
        for (id in listOf("retire-retry-button", "retire-force-server-button", "retire-back-button")) {
            composeTestRule.onNodeWithTag(id).assertDoesNotExist()
        }
    }

    @Test
    fun aRunStoppedOnAFailureOffersRetryAndBack() {
        var retried = 0
        render(Possibility.Possible, Possibility.Absent, Possibility.Possible, onRetry = { retried++ })
        composeTestRule.onNodeWithTag("retire-retry-button").assertIsEnabled().performClick()
        assertEquals(1, retried)
        composeTestRule.onNodeWithTag("retire-back-button").assertIsEnabled()
        composeTestRule.onNodeWithTag("retire-force-server-button").assertDoesNotExist()
    }

    @Test
    fun aStandingOfferShowsTheForceServerButton() {
        render(Possibility.Possible, Possibility.Possible, Possibility.Possible)
        composeTestRule.onNodeWithTag("retire-force-server-button").assertIsEnabled()
    }
}
