package com.fauna.app.ui.screen.settings

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.navigation.NavController
import com.fauna.app.R
import com.fauna.app.ui.components.DisabledControlReasonText
import com.fauna.app.ui.navigation.LocalAppMessages
import com.fauna.app.ui.util.askForm
import com.fauna.app.ui.util.blockedReason
import com.fauna.app.ui.util.faunaFormGate
import com.fauna.app.ui.util.faunaGate
import com.fauna.app.ui.util.isPossible
import com.fauna.app.ui.util.isShown
import com.fauna.app.ui.util.localized
import com.fauna.app.ui.util.pressAsked
import com.fauna.app.ui.util.resolveLocalized
import com.fauna.app.ui.util.stringResourceFmt
import com.fauna.app.ui.viewmodel.MailListMembersVM
import uniffi.fauna_client_mail_settings.ImportResult
import uniffi.fauna_client_mail_settings.MemberStatus
import uniffi.fauna_client_mail_settings.MemberView
import uniffi.fauna_client_mail_settings.memberAddPossibility
import uniffi.fauna_client_mail_settings.memberImportPossibility
import uniffi.fauna_client_mail_settings.memberResubscribePossibility
import uniffi.fauna_client_mail_settings.memberUnsubscribePossibility
import uniffi.fauna_client_mail_settings.memberStatusLabel
import uniffi.fauna_core.Possibility
import social.fauna.generated.Ids
import com.fauna.app.ui.controls.Button
import com.fauna.app.ui.controls.OutlinedButton
import com.fauna.app.ui.controls.OutlinedTextField

/**
 * The `mail-list-members` page (`mail-mass-mailing.md`): one list's members —
 * add / batch-import / unsubscribe / resubscribe. Reached from a `mail-lists`
 * row's members button (the list id + name arrive as nav args).
 *
 * Stateless [MailListMembersContent] is split out for the Compose test harness;
 * the VM-bound [MailListMembersScreen] is the wrapper the NavHost mounts. The
 * backend is live; actions dispatch through the shared machine to the real
 * RPCs, with a failure surfacing via the global error-message banner. Mirrors
 * the Linux lead (apps/fauna-linux/src/settings/mail_list_members.rs).
 */
@Composable
fun MailListMembersScreen(
    navController: NavController,
    listIdHex: String,
    listName: String,
    vm: MailListMembersVM = hiltViewModel(),
) {
    LaunchedEffect(listIdHex) { vm.bind(listIdHex, listName) }

    val snapshot by vm.snapshot.collectAsState()
    val hydrated by vm.hydrated.collectAsState()
    val errorMessage by vm.errorMessage.collectAsState()
    val appMessages = LocalAppMessages.current
    val context = LocalContext.current

    LaunchedEffect(errorMessage) { errorMessage?.let { appMessages.showError(it) } }

    MailListMembersContent(
        listName = snapshot.listName.ifEmpty { listName },
        members = snapshot.members,
        hydrated = hydrated,
        subscribedCount = snapshot.subscribedCount,
        unsubscribedCount = snapshot.unsubscribedCount,
        lastImport = snapshot.lastImport,
        // Resolve the status label through the shared single-source map
        // (fauna_client_mail_settings::member_status_label → LocalizedText key),
        // kept in the stateful Screen so the Content stays Robolectric-safe (no FFI).
        statusLabel = { status -> resolveLocalized(context, memberStatusLabel(status)).orEmpty() },
        onBack = { navController.popBackStack() },
        onAddMember = vm::addMember,
        onBatchImport = vm::batchImport,
        // The sheets' shared draft answers (`member_add_possibility`,
        // `member_import_possibility`), FFI kept here off the Content.
        addAnswer = { askForm { memberAddPossibility(it) } },
        importAnswer = { askForm { memberImportPossibility(it) } },
        onRefuse = { appMessages.showError(it) },
        onUnsubscribe = vm::unsubscribe,
        onResubscribe = vm::resubscribe,
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MailListMembersContent(
    listName: String,
    members: List<MemberView>,
    // Loading-vs-loaded (`ui/README.md` rule 5). Defaults true so
    // existing/other-purpose call sites keep rendering the resolved state.
    hydrated: Boolean = true,
    subscribedCount: UInt,
    unsubscribedCount: UInt,
    // The last import's tally (`MailListMembersSnapshot.last_import`), painted as
    // the shared `mail_lists.import_result` line on `mail-list-members-import-result`
    // and hidden again when the import sheet reopens (tui's `import_result_shown`).
    lastImport: ImportResult? = null,
    statusLabel: (MemberStatus) -> String,
    // The two row actions' answers over the member's status — the shared
    // `member_unsubscribe_possibility` / `member_resubscribe_possibility` (each
    // absent unless the member is in the state it acts on). Fail open off the
    // native path; a test seeds plain answers.
    unsubscribeAnswer: (MemberStatus) -> Possibility =
        { askForm { memberUnsubscribePossibility(it) } },
    resubscribeAnswer: (MemberStatus) -> Possibility =
        { askForm { memberResubscribePossibility(it) } },
    onBack: () -> Unit,
    onAddMember: (String) -> Unit,
    onBatchImport: (String) -> Unit,
    onUnsubscribe: (String) -> Unit,
    onResubscribe: (String) -> Unit,
    // `mail-list-members-add-sheet-submit-button`'s and the import submit's
    // answers over the draft (`mail-settings.md` § Errors & edge cases, *The
    // in-page predicates*): each submit paints from its answer and asks it
    // again at the press, refusing with its reason on [onRefuse]. The Screen
    // passes the shared `member_add_possibility` / `member_import_possibility`.
    addAnswer: (String) -> Possibility = { Possibility.Possible },
    importAnswer: (String) -> Possibility = { Possibility.Possible },
    onRefuse: (String) -> Unit = {},
) {
    val context = LocalContext.current
    var showAdd by remember { mutableStateOf(false) }
    var showImport by remember { mutableStateOf(false) }
    var addAddress by remember { mutableStateOf("") }
    var importText by remember { mutableStateOf("") }
    // The tally the user already dismissed by reopening the sheet; cleared at
    // submit so a second import with identical counts still paints.
    var dismissedImport by remember { mutableStateOf<ImportResult?>(null) }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        if (listName.isNotEmpty()) listName else stringResource(R.string.mail_lists_members_title),
                        modifier = Modifier.testTag(Ids.PAGE_HEADING),
                    )
                },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(
                            Icons.AutoMirrored.Filled.ArrowBack,
                            contentDescription = stringResource(R.string.common_back),
                        )
                    }
                },
            )
        }
    ) { padding ->
        Column(
            modifier = Modifier
                .padding(padding)
                .padding(16.dp)
                .fillMaxSize()
                .verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                stringResourceFmt(
                    R.string.mail_lists_summary_fmt,
                    subscribedCount.toString(),
                    unsubscribedCount.toString(),
                ),
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_SUMMARY),
            )

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(
                    onClick = { showAdd = true; addAddress = "" },
                    modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_ADD_BUTTON)
                        .settingsSearchTarget(Ids.MAIL_LIST_MEMBERS_ADD_BUTTON),
                ) { Text(stringResource(R.string.mail_lists_add_member_button)) }
                OutlinedButton(
                    onClick = { showImport = true; importText = ""; dismissedImport = lastImport },
                    modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_IMPORT_BUTTON),
                ) { Text(stringResource(R.string.mail_lists_import_button)) }
            }

            if (showAdd) {
                Card(modifier = Modifier.fillMaxWidth()) {
                    Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(
                            value = addAddress,
                            onValueChange = { addAddress = it },
                            label = { Text(stringResource(R.string.mail_lists_add_member_placeholder)) },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_LIST_MEMBERS_ADD_SHEET_ADDRESS_INPUT),
                        )
                        // The sheet's SUBMIT declares; its address input, its
                        // cancel and the opener that revealed it all stay live
                        // (the commit gates, not the buffer; arming is local).
                        // ⚠ It carries its own answer too — an empty address
                        // is refused with no nest in sight — so the gate
                        // composes with it rather than replacing it.
                        val addDraft = addAnswer(addAddress)
                        val addGate = faunaGate(
                            "fauna.bridges.add_list_member",
                            enabled = addDraft.isPossible,
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(
                                onClick = {
                                    pressAsked(context, addAnswer(addAddress), onRefuse) {
                                        onAddMember(addAddress)
                                        showAdd = false
                                    }
                                },
                                enabled = addGate.enabled,
                                modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_ADD_SHEET_SUBMIT_BUTTON),
                            ) { Text(stringResource(R.string.mail_lists_add_member_submit)) }
                            OutlinedButton(
                                onClick = { showAdd = false },
                                modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_ADD_SHEET_CANCEL_BUTTON),
                            ) { Text(stringResource(R.string.mail_lists_add_member_cancel)) }
                        }
                        DisabledControlReasonText(addGate.reason ?: localized(addDraft.blockedReason))
                    }
                }
            }

            if (lastImport != null && lastImport != dismissedImport) {
                Text(
                    stringResourceFmt(
                        R.string.mail_lists_import_result,
                        lastImport.added.toString(),
                        lastImport.skippedDuplicate.toString(),
                        lastImport.skippedInvalid.toString(),
                    ),
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_IMPORT_RESULT),
                )
            }

            if (showImport) {
                Card(modifier = Modifier.fillMaxWidth()) {
                    Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(
                            value = importText,
                            onValueChange = { importText = it },
                            label = { Text(stringResource(R.string.mail_lists_import_placeholder)) },
                            minLines = 3,
                            modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_LIST_MEMBERS_IMPORT_SHEET_INPUT),
                        )
                        // Same split as the add sheet: the import textarea and
                        // cancel stay live, the submit declares.
                        val importDraft = importAnswer(importText)
                        val importGate = faunaGate(
                            "fauna.bridges.batch_import_list_members",
                            enabled = importDraft.isPossible,
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(
                                onClick = {
                                    pressAsked(context, importAnswer(importText), onRefuse) {
                                        dismissedImport = null
                                        onBatchImport(importText)
                                        showImport = false
                                    }
                                },
                                enabled = importGate.enabled,
                                modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_IMPORT_SHEET_SUBMIT_BUTTON),
                            ) { Text(stringResource(R.string.mail_lists_import_submit)) }
                            OutlinedButton(
                                onClick = { showImport = false },
                                modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_IMPORT_SHEET_CANCEL_BUTTON),
                            ) { Text(stringResource(R.string.mail_lists_import_cancel)) }
                        }
                        DisabledControlReasonText(importGate.reason ?: localized(importDraft.blockedReason))
                    }
                }
            }

            // Loading vs. loaded (`ui/README.md` rule 5). Android's route
            // always supplies a concrete list id (`bind` is unreachable with
            // no list open — see MailListMembersVM.hydrated), so the only two
            // reachable states are "still loading" and "a real list's
            // snapshot has landed". Unlike the pre-fix code, a real list with
            // zero members renders NO chrome once loaded — matches tui's
            // reference (apps/fauna-tui/src/settings/mail_list_members.rs):
            // Add/Import are enabled by then and the subscribed/unsubscribed
            // count summary above already communicates the state, so a
            // separate empty-state reason would be redundant. This also
            // drops the prior bug that borrowed the Lists page's
            // `mail_lists_empty` ("No lists yet") under a Members heading.
            if (!hydrated) {
                Text(
                    stringResource(R.string.mail_lists_members_loading),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else if (members.isNotEmpty()) {
                members.forEach { member ->
                    MemberRow(
                        member = member,
                        statusLabel = statusLabel,
                        unsubscribe = unsubscribeAnswer(member.status),
                        resubscribe = resubscribeAnswer(member.status),
                        onUnsubscribe = onUnsubscribe,
                        onResubscribe = onResubscribe,
                    )
                }
            }
        }
    }
}

/** One `mail-list-members-list-item` row, projected from a [MemberView]. The
 *  status label comes from the shared `member_status_label` map via [statusLabel]
 *  (injected so this Content stays FFI-free for Robolectric). */
@Composable
private fun MemberRow(
    member: MemberView,
    statusLabel: (MemberStatus) -> String,
    unsubscribe: Possibility,
    resubscribe: Possibility,
    onUnsubscribe: (String) -> Unit,
    onResubscribe: (String) -> Unit,
) {
    val statusText = statusLabel(member.status)

    Card(modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_LIST_MEMBERS_LIST_ITEM)) {
        Row(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    member.address,
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_LIST_ITEM_ADDRESS),
                )
                Text(
                    member.subscribedAtMs?.toString() ?: "—",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_LIST_ITEM_SUBSCRIBED_AT),
                )
                Text(
                    statusText,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_LIST_ITEM_STATUS),
                )
            }
            // ⚠ NOT a discriminant, despite reading like one. The row renders
            // two DIFFERENT controls with two different ids under an `if` —
            // `subscribed` picks which button *exists*, not which kind one
            // button issues — so each is an ordinary single-kind declaration
            // with its own literal. (Contrast the backups destination form,
            // where one control's kind turns on form state and the gate must be
            // handed the same expression the action takes.)
            if (unsubscribe.isShown) {
                val unsubscribeGate = faunaFormGate(
                    unsubscribe,
                    faunaGate("fauna.bridges.unsubscribe_list_member", enabled = unsubscribe.isPossible),
                )
                Column(horizontalAlignment = Alignment.End) {
                    OutlinedButton(
                        onClick = { if (unsubscribe.isPossible) onUnsubscribe(member.address) },
                        enabled = unsubscribeGate.enabled,
                        modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_LIST_ITEM_UNSUBSCRIBE_BUTTON),
                    ) { Text(stringResource(R.string.mail_lists_unsubscribe)) }
                    DisabledControlReasonText(unsubscribeGate.reason)
                }
            }
            if (resubscribe.isShown) {
                val resubscribeGate = faunaFormGate(
                    resubscribe,
                    faunaGate("fauna.bridges.resubscribe_list_member", enabled = resubscribe.isPossible),
                )
                Column(horizontalAlignment = Alignment.End) {
                    OutlinedButton(
                        onClick = { if (resubscribe.isPossible) onResubscribe(member.address) },
                        enabled = resubscribeGate.enabled,
                        modifier = Modifier.testTag(Ids.MAIL_LIST_MEMBERS_LIST_ITEM_RESUBSCRIBE_BUTTON),
                    ) { Text(stringResource(R.string.mail_lists_resubscribe)) }
                    DisabledControlReasonText(resubscribeGate.reason)
                }
            }
        }
    }
}
