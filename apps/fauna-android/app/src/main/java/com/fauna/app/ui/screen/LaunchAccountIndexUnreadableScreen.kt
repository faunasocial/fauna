package com.fauna.app.ui.screen

import androidx.compose.foundation.layout.*
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.fauna.app.R
import social.fauna.generated.Ids
import com.fauna.app.ui.util.askForm
import com.fauna.app.ui.util.isPossible
import com.fauna.app.ui.util.isShown
import uniffi.fauna_core.Possibility
import uniffi.fauna_launch_machine.AccountIndexRefusal
import uniffi.fauna_launch_machine.accountIndexStartOverPossibility
import com.fauna.app.ui.controls.Button

/**
 * Launch-screen `launch_account_index_unreadable` surface: the saved account
 * index is present and this build cannot use it
 * (`version-compatibility.md` § 5 item 9). Never a retry or fallthrough — the
 * nest was never contacted. The `NewerBuild` verdict offers nothing else; the
 * `Malformed` verdict reveals a start-over confirm on a first press (a
 * purely local reveal — `onReset` is called only from the confirm, never the
 * reveal). Twin of `apps/fauna-tui/src/launch.rs`'s
 * `LaunchSurface::AccountIndexUnreadable`.
 */
@Composable
fun LaunchAccountIndexUnreadableScreen(
    refusal: AccountIndexRefusal,
    onReset: () -> Unit,
    // The start-over answer — the shared `account_index_start_over_possibility`
    // (absent on a newer build's index). Both buttons paint from it and the
    // confirm asks it again; fails open off the native path, a test seeds one.
    startOver: (AccountIndexRefusal) -> Possibility =
        { askForm { accountIndexStartOverPossibility(it) } },
) {
    var confirming by remember(refusal) { mutableStateOf(false) }
    val startOverAnswer = startOver(refusal)

    val message = when {
        refusal is AccountIndexRefusal.NewerBuild -> stringResource(R.string.onboarding_launch_index_newer_build)
        confirming -> stringResource(R.string.onboarding_launch_index_malformed_reset_residual)
        else -> stringResource(R.string.onboarding_launch_index_malformed)
    }

    Column(
        modifier = Modifier.fillMaxSize().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Text(
            message,
            style = MaterialTheme.typography.bodyLarge,
            textAlign = TextAlign.Center,
            modifier = Modifier.testTag(Ids.ACCOUNT_INDEX_REFUSAL_WARNING),
        )
        if (startOverAnswer.isShown) {
            Spacer(Modifier.height(32.dp))
            if (confirming) {
                Button(
                    onClick = { if (startOverAnswer.isPossible) onReset() },
                    enabled = startOverAnswer.isPossible,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag(Ids.ACCOUNT_INDEX_RESET_CONFIRM_BUTTON),
                ) { Text(stringResource(R.string.onboarding_launch_index_malformed_reset_confirm)) }
            } else {
                Button(
                    onClick = { if (startOverAnswer.isPossible) confirming = true },
                    enabled = startOverAnswer.isPossible,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag(Ids.ACCOUNT_INDEX_RESET_BUTTON),
                ) { Text(stringResource(R.string.onboarding_launch_index_malformed_reset)) }
            }
        }
    }
}
