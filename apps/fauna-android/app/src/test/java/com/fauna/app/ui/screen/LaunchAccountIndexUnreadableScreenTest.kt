package com.fauna.app.ui.screen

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
import social.fauna.generated.Ids
import uniffi.fauna_core.Possibility
import uniffi.fauna_launch_machine.AccountIndexRefusal

/**
 * The account-index-unreadable launch surface painted from the shared
 * `account_index_start_over_possibility` (`docs/goal/ui/README.md` § Offer only
 * what is possible, rule 6): absent → neither reset button is composed;
 * possible → the reset reveals the confirm, the confirm resets. Seeded answers,
 * no FFI.
 */
@RunWith(FaunaRobolectricTestRunner::class)
@Config(sdk = [34])
class LaunchAccountIndexUnreadableScreenTest {

    @get:Rule
    val composeTestRule = createComposeRule()

    @Test
    fun anAbsentStartOverAnswerOffersNeitherButton() {
        composeTestRule.setContent {
            LaunchAccountIndexUnreadableScreen(
                refusal = AccountIndexRefusal.NewerBuild(1.toUShort(), 1.toUShort(), 1.toUShort()),
                onReset = {},
                startOver = { Possibility.Absent },
            )
        }
        composeTestRule.onNodeWithTag(Ids.ACCOUNT_INDEX_RESET_BUTTON).assertDoesNotExist()
        composeTestRule.onNodeWithTag(Ids.ACCOUNT_INDEX_RESET_CONFIRM_BUTTON).assertDoesNotExist()
    }

    @Test
    fun aPossibleStartOverAnswerRevealsTheConfirmThenResets() {
        var reset = 0
        composeTestRule.setContent {
            LaunchAccountIndexUnreadableScreen(
                refusal = AccountIndexRefusal.Malformed,
                onReset = { reset++ },
                startOver = { Possibility.Possible },
            )
        }
        composeTestRule.onNodeWithTag(Ids.ACCOUNT_INDEX_RESET_BUTTON).assertIsEnabled().performClick()
        assertEquals(0, reset)
        composeTestRule.onNodeWithTag(Ids.ACCOUNT_INDEX_RESET_CONFIRM_BUTTON).assertIsEnabled().performClick()
        assertEquals(1, reset)
    }
}
