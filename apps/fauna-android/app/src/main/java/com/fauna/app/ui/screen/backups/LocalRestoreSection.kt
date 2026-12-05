package com.fauna.app.ui.screen.backups

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import com.fauna.app.R
import com.fauna.app.ui.components.DisabledControlReasonText
import com.fauna.app.ui.navigation.LocalAppMessages
import com.fauna.app.ui.util.askForm
import com.fauna.app.ui.util.faunaFormGate
import com.fauna.app.ui.util.faunaGate
import com.fauna.app.ui.util.formRefusal
import com.fauna.app.ui.util.blockedReason
import com.fauna.app.ui.util.isPossible
import com.fauna.app.ui.util.localized
import com.fauna.app.ui.viewmodel.LocalRestoreVM
import com.fauna.app.ui.viewmodel.RestoreProgress
import com.fauna.ffi.FfiSnapshotSummary
import com.fauna.ffi.restoreInputsPossibility
import com.fauna.ffi.restorePossibility
import com.fauna.ffi.restoreSnapshotSelectPossibility
import com.fauna.ffi.restoreSourcePossibility
import uniffi.fauna_core.Possibility
import com.fauna.ffi.snapshotRestoreOptionLabel
import social.fauna.generated.Ids
import com.fauna.app.ui.controls.Button
import com.fauna.app.ui.controls.DropdownMenuItem
import com.fauna.app.ui.controls.OutlinedTextField
import com.fauna.app.ui.controls.ExposedDropdownMenuBox

/**
 * The local-restore action card on the Backups page
 * (`docs/goal/ui/backups.md` § Restore from backup destination → the
 * disaster-recovery / local-restore path). Lifts the linux lead
 * (apps/fauna-linux/src/views/backups/restore.rs `build_local_restore_action`)
 * onto Compose over the shared `fauna-client-snapshots` crate (priority #1
 * uniform; same ui.yaml IDs).
 *
 * The wired path is a **local** single-snapshot restore: pick a message-kind
 * snapshot, re-type its id (the friction bar), dispatch `restore_message_kind`
 * once. `restore-source-select` (the cross-location backup-destination picker) is
 * disabled at zero destinations; the cross-location chunk pull is fauna-sync's
 * Plan 4 (backups.md § Impl-status), so it stays informational here.
 *
 * Stateless [LocalRestoreContent] is split out for the Robolectric harness; the
 * VM-bound [LocalRestoreSection] is what the Backups page mounts.
 */
@Composable
fun LocalRestoreSection(
    snapshotsChanged: Int = 0,
    vm: LocalRestoreVM = hiltViewModel(),
) {
    val snapshots by vm.snapshots.collectAsState()
    val destinationCount by vm.destinationCount.collectAsState()
    val progress by vm.progress.collectAsState()
    val configAbsent by vm.configAbsent.collectAsState()
    val errorMessage by vm.errorMessage.collectAsState()
    val appMessages = LocalAppMessages.current

    LaunchedEffect(errorMessage) { appMessages.showError(errorMessage) }
    LaunchedEffect(Unit) { vm.refresh() }
    // A snapshot gesture above changed which snapshots exist: re-read the
    // picker so a kind snapshot just taken is offered here (`ui/backups.md`
    // § Snapshot-list shape → *Kind entries*).
    LaunchedEffect(snapshotsChanged) { if (snapshotsChanged > 0) vm.rereadSnapshots() }

    LocalRestoreContent(
        snapshots = snapshots,
        destinationCount = destinationCount,
        progress = progress,
        configAbsent = configAbsent,
        onRestore = vm::restore,
        onError = appMessages::showError,
    )
}

/** The `restore-kind-checkbox` set in paint order, `KIND_ENTRIES` order: the
 *  wire kind token and the checkbox label a snapshot of that kind is named by
 *  (never the raw token — `card`/`conv` mean nothing to the reader). */
private val RESTORE_KINDS = listOf(
    "mail" to R.string.backups_restore_kinds_mail,
    "calendar" to R.string.backups_restore_kinds_calendar,
    "card" to R.string.backups_restore_kinds_contacts,
    "post" to R.string.backups_restore_kinds_posts,
    "conv" to R.string.backups_restore_kinds_conversations,
)

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun LocalRestoreContent(
    snapshots: List<FfiSnapshotSummary>,
    destinationCount: Int,
    progress: RestoreProgress,
    configAbsent: Boolean,
    onRestore: (Long, String) -> Unit,
    /** A refused gesture's reason, to the page's one `error-message` surface. */
    onError: (String) -> Unit = {},
) {
    var selectedIndex by remember(snapshots) { mutableStateOf(0) }
    var confirm by remember { mutableStateOf(TextFieldValue("")) }
    // Five per-kind checkboxes, all default-checked; an unticked kind disarms
    // `restore-confirm-button` for a picked snapshot of that kind.
    val kindChecked = remember { mutableStateListOf(*BooleanArray(RESTORE_KINDS.size) { true }.toTypedArray()) }

    val context = LocalContext.current
    val selected = snapshots.getOrNull(selectedIndex)
    // The section's state as the shared predicates take it, then their answers
    // (`fauna_backups_machine::possibility::{restore_inputs_possibility,
    // restore_possibility}`): every control below paints from these and every
    // gesture asks them again — no hand-written enable predicate.
    val ask = restoreAskOf(selected?.id, selected?.messageKind, RESTORE_KINDS.map { it.first }, kindChecked)
    val running = progress == RestoreProgress.RUNNING
    val inputs = askForm { restoreInputsPossibility(ask.snapshotId, ask.kindTicked) }
    // The two pickers: a configured destination (`restore_source_possibility`)
    // and a snapshot (`restore_snapshot_select_possibility`) to pick.
    val source = askForm { restoreSourcePossibility(destinationCount.toUInt()) }
    val snapshotSelect = askForm { restoreSnapshotSelectPossibility(snapshots.size.toUInt()) }
    val restoreAnswer = askForm {
        restorePossibility(running, ask.snapshotId, ask.kindTicked, confirm.text)
    }
    // Rule 6's second half for the inputs: a refused gesture says why on
    // `error-message` and changes nothing.
    val inputsRefused: () -> Boolean = {
        val asked = askForm { restoreInputsPossibility(ask.snapshotId, ask.kindTicked) }
        val refusal = formRefusal(context, asked)
        refusal?.reason?.let(onError)
        refusal != null
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            stringResource(R.string.backups_restore_local_title),
            style = MaterialTheme.typography.titleMedium,
        )

        // ── restore-source-select — backup-destination picker, painted from the
        // shared `restore_source_possibility` (its reason names where one is
        // added). The cross-location chunk pull is fauna-sync Plan 4; the wired
        // source here is the local snapshot picker below.
        OutlinedTextField(
            value = "",
            onValueChange = {},
            readOnly = true,
            enabled = source.isPossible,
            label = { Text(stringResource(R.string.backups_backup_destinations_title)) },
            modifier = Modifier.fillMaxWidth().testTag(Ids.RESTORE_SOURCE_SELECT),
        )
        DisabledControlReasonText(localized(source.blockedReason))

        // ── restore-snapshot-select — local message-kind snapshot picker.
        SnapshotSelect(
            snapshots = snapshots,
            selectedIndex = selectedIndex,
            answer = snapshotSelect,
            onSelect = { selectedIndex = it },
        )

        // ── restore-kinds-checkboxes ──
        FlowRow(
            modifier = Modifier.testTag(Ids.RESTORE_KINDS_CHECKBOXES),
            verticalArrangement = Arrangement.Center,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            RESTORE_KINDS.forEachIndexed { index, (_, labelRes) ->
                KindCheckbox(
                    checked = kindChecked[index],
                    enabled = inputs.isPossible,
                    onChecked = { if (!inputsRefused()) kindChecked[index] = it },
                    label = stringResource(labelRes),
                )
            }
        }
        DisabledControlReasonText(localized(inputs.blockedReason))

        // ── restore-confirm-input — friction bar (re-type the snapshot id) ──
        OutlinedTextField(
            value = confirm,
            onValueChange = { if (!inputsRefused()) confirm = it },
            enabled = inputs.isPossible,
            singleLine = true,
            label = { Text(stringResource(R.string.backups_restore_confirm_placeholder)) },
            modifier = Modifier.fillMaxWidth().testTag(Ids.RESTORE_CONFIRM_INPUT),
        )

        // ── restore-confirm-button — enabled iff typed id == selected id ──
        // The friction bar's re-typed id and the kind checkboxes above are
        // buffers and stay live with no nest; this button is the commit, and
        // it dispatches `fauna.filesync.snapshot.restore_message_kind`. The
        // page's own predicate is handed over rather than re-tested, so an
        // incomplete friction bar or a running restore still wins on a
        // connected nest.
        val restoreGate = faunaGate(
            "fauna.filesync.snapshot.restore_message_kind",
            enabled = restoreAnswer.isPossible,
        )
        val restoreConfirm = faunaFormGate(restoreAnswer, restoreGate)
        Button(
            onClick = {
                val asked = askForm {
                    restorePossibility(running, ask.snapshotId, ask.kindTicked, confirm.text)
                }
                val refusal = formRefusal(context, asked)
                if (refusal != null) {
                    refusal.reason?.let(onError)
                } else {
                    selected?.let { onRestore(it.id, confirm.text) }
                }
            },
            enabled = restoreConfirm.enabled,
            modifier = Modifier.testTag(Ids.RESTORE_CONFIRM_BUTTON),
        ) { Text(stringResource(R.string.backups_restore_confirm_button)) }
        // While nothing exists to restore, the inputs' line above already says
        // so; one reason under a dead section, never two stacked.
        DisabledControlReasonText(if (inputs.isPossible) restoreConfirm.reason else null)

        // ── restore-progress ──
        Text(
            text = when (progress) {
                RestoreProgress.IDLE -> stringResource(R.string.backups_restore_progress_idle)
                RestoreProgress.RUNNING -> stringResource(R.string.backups_restore_progress_running)
                RestoreProgress.DONE -> stringResource(R.string.backups_restore_progress_done)
            },
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.testTag(Ids.RESTORE_PROGRESS),
        )
        // ── restore-warning — config_present == false: the restore succeeded
        // but the bridge can't sign in after restart until the account's
        // configuration is restored too (backups.md § Restore from backup
        // destination). Its own id, never error-message. ──
        if (configAbsent) {
            Text(
                stringResource(R.string.backups_restore_warning_config_absent),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.testTag(Ids.RESTORE_WARNING),
            )
        }
    }
}

/** `restore-snapshot-select` — a read-only dropdown of message-kind snapshots,
 *  labelled "{kind} (#{id})" (mirrors linux `populate_snapshot_select`). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SnapshotSelect(
    snapshots: List<FfiSnapshotSummary>,
    selectedIndex: Int,
    answer: Possibility,
    onSelect: (Int) -> Unit,
) {
    var expanded by remember { mutableStateOf(false) }
    // The shared `restore_snapshot_select_possibility`: blocked with its
    // reason while there is no snapshot to pick.
    val empty = !answer.isPossible
    val label = if (empty) {
        localized(answer.blockedReason).orEmpty()
    } else {
        snapshots.getOrNull(selectedIndex)?.let { snapshotLabel(it) }.orEmpty()
    }

    ExposedDropdownMenuBox(
        expanded = expanded && !empty,
        onExpandedChange = { if (!empty) expanded = !expanded },
    ) {
        OutlinedTextField(
            value = label,
            onValueChange = {},
            readOnly = true,
            enabled = !empty,
            trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(expanded = expanded && !empty) },
            modifier = Modifier
                .menuAnchor()
                .fillMaxWidth()
                .testTag(Ids.RESTORE_SNAPSHOT_SELECT),
        )
        ExposedDropdownMenu(expanded = expanded && !empty, onDismissRequest = { expanded = false }) {
            snapshots.forEachIndexed { index, snap ->
                DropdownMenuItem(
                    text = { Text(snapshotLabel(snap)) },
                    onClick = {
                        onSelect(index)
                        expanded = false
                    },
                )
            }
        }
    }
}

@Composable
private fun KindCheckbox(
    checked: Boolean,
    enabled: Boolean,
    onChecked: (Boolean) -> Unit,
    label: String,
) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Checkbox(
            checked = checked,
            onCheckedChange = onChecked,
            enabled = enabled,
            modifier = Modifier.testTag(Ids.RESTORE_KIND_CHECKBOX),
        )
        Text(label, style = MaterialTheme.typography.bodyMedium)
    }
}

@Composable
private fun snapshotLabel(snap: FfiSnapshotSummary): String {
    val labelRes = RESTORE_KINDS.firstOrNull { it.first == snap.messageKind }?.second
    return snapshotRestoreOptionLabel(labelRes?.let { stringResource(it) } ?: snap.messageKind, snap.id)
}
