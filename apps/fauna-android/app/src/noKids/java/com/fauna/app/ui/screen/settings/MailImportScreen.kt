package com.fauna.app.ui.screen.settings

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.navigation.NavController
import com.fauna.app.R
import com.fauna.app.core.UrlOpener
import com.fauna.app.ui.components.DisabledControlReasonText
import com.fauna.app.ui.components.rememberTwoClickArm
import com.fauna.app.ui.navigation.LocalAppMessages
import com.fauna.app.ui.util.MailTransferText
import com.fauna.app.ui.util.AutomationAttributePack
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
import com.fauna.app.ui.viewmodel.MailImportVM
import uniffi.fauna_client_mail_settings.ImportMailboxProgress
import uniffi.fauna_client_mail_settings.ImportPauseReason
import uniffi.fauna_client_mail_settings.ImportSessionState
import uniffi.fauna_client_mail_settings.ImportSourceKind
import uniffi.fauna_client_mail_settings.ImportStep
import uniffi.fauna_client_mail_settings.ImportTlsMode
import uniffi.fauna_client_mail_settings.MailImportSnapshot
import uniffi.fauna_client_mail_settings.MicrosoftSignInState
import uniffi.fauna_client_mail_settings.SourceMailboxOption
import uniffi.fauna_client_mail_settings.importMailboxProgressText
import uniffi.fauna_client_mail_settings.importSelectedTotals
import uniffi.fauna_client_mail_settings.importSourceKindLabel
import uniffi.fauna_client_mail_settings.importTlsModeLabel
import uniffi.fauna_client_mail_settings.mailImportDismissPossibility
import uniffi.fauna_client_mail_settings.mailImportForgetSourcePossibility
import uniffi.fauna_client_mail_settings.mailImportNextPossibility
import uniffi.fauna_client_mail_settings.mailImportRestartPossibility
import uniffi.fauna_client_mail_settings.mailImportRunControlPossibility
import uniffi.fauna_client_mail_settings.mailImportSkipRestPossibility
import uniffi.fauna_client_mail_settings.mailImportOutlookSourcePossibility
import uniffi.fauna_client_mail_settings.mailImportStartPossibility
import uniffi.fauna_core.Possibility
import social.fauna.generated.Ids
import com.fauna.app.ui.controls.Button
import com.fauna.app.ui.controls.OutlinedButton
import com.fauna.app.ui.controls.OutlinedTextField

/**
 * The per-account `mail-import` wizard (`mailbox-migration.md`): Source → Scope
 * → Confirm → Progress → Done, pulling a person's existing mail off a foreign
 * IMAP server (Gmail / Outlook / iCloud / generic) into their Fauna mailbox. A
 * sub-page of the mail-settings hub; the five steps share one element set, shown
 * conditionally by `snapshot.step`.
 *
 * Stateless [MailImportContent] is split out for the Compose test harness; the
 * VM-bound [MailImportScreen] is the wrapper the NavHost mounts. Leads: tui
 * (apps/fauna-tui/src/settings/mail_import.rs) and linux
 * (apps/fauna-linux/src/settings/mail_import.rs).
 *
 * ## Unlike [MailExportScreen], the backend is REAL
 *
 * Both machine seams ship, so Connect dials a genuine foreign server and
 * Start/Pause/Resume/Cancel drive a genuine `import_sessions` row. Anything on
 * the error banner is a real nest or source answer.
 *
 * ## Per-provider Source-step field visibility
 *
 * `mailbox-migration.md` § Wizard steps step 1's "Required fields", as
 * transcribed by the tui lead: Gmail/iCloud show username + app-password (plus
 * that provider's help line); Outlook shows the address and **Sign in with
 * Microsoft** — no password, no host, no Connect (the IMAP fallback is
 * withdrawn; § Microsoft sign-in — the device-code grant); Generic shows the
 * IMAP fields alone. `source-username` is the one field painted for every kind.
 *
 * ## The Outlook source signs in with Microsoft
 *
 * The button asks the VM for a code ([MailImportVM.signInWithMicrosoft]); while
 * Microsoft's code is out, `mail-import-source-oauth-code` paints the code and
 * the address beside an id-less **Open in browser**, its `code` and `url`
 * attributes packed on the node, and the grant connects by itself — the step
 * moves on to Scope with nothing more pressed. The Outlook source is painted
 * from the shared answer `mail_import_outlook_source_possibility`
 * (`mailbox-migration.md`; `ui/README.md` § Offer only what is possible,
 * rules 2 and 6): absent on a build with no Microsoft sign-in transport — the
 * picker leaves Outlook out and no button is painted — blocked with the
 * unavailable reason while no registration is saved (the button inert beside
 * it), possible otherwise.
 *
 * ## The text fields are DRAFTS, committed at the transition
 *
 * Every Source/Scope field is `remember`ed here and the whole form commits as
 * ONE ordered dispatch at Connect / Next ([MailImportVM.connect] /
 * [MailImportVM.scopeNext]) — tui's `connect_actions` / `scope_next_actions`. A
 * `Set*` per keystroke would be an FFI hop per character, and on the leads it
 * also races the Connect tap badly enough to log in with a truncated password.
 * Because the drafts live here and `render` never writes back into them, a
 * failed connect keeps the credentials on screen for the retry § Wizard steps
 * step 2 promises.
 */
@Composable
fun MailImportScreen(
    navController: NavController,
    vm: MailImportVM = hiltViewModel(),
) {
    val snapshot by vm.snapshot.collectAsState()
    val errorMessage by vm.errorMessage.collectAsState()
    val appMessages = LocalAppMessages.current
    val context = LocalContext.current

    LaunchedEffect(errorMessage) { errorMessage?.let { appMessages.showError(it) } }

    MailImportContent(
        snapshot = snapshot,
        // The Outlook source's shared answer; FFI lives here, off the testable
        // Content.
        outlookAnswer = mailImportOutlookSourcePossibility(snapshot),
        // The two picker vocabularies come from the shared Rust maps; FFI lives
        // here, off the testable Content (the MailExportScreen shape).
        sourceKindLabel = { k -> resolveLocalized(context, importSourceKindLabel(k)).orEmpty() },
        tlsModeLabel = { m -> resolveLocalized(context, importTlsModeLabel(m)).orEmpty() },
        onBack = { navController.popBackStack() },
        onSelectSourceKind = vm::selectSourceKind,
        onSetTlsMode = vm::setTlsMode,
        onConnect = vm::connect,
        onSignInWithMicrosoft = vm::signInWithMicrosoft,
        onToggleMailbox = vm::toggleMailbox,
        onScopeNext = vm::scopeNext,
        onPrev = vm::back,
        onStart = vm::start,
        onPause = vm::pause,
        onResume = vm::resume,
        onCancel = vm::cancel,
        onSkipRest = vm::skipRest,
        onRestart = vm::restart,
        onDismiss = vm::dismiss,
        onForgetSource = vm::forgetSource,
        onSetImportDuplicates = vm::setImportDuplicates,
        onViewImported = { navController.popBackStack() },
        onRefuse = { appMessages.showError(it) },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MailImportContent(
    snapshot: MailImportSnapshot,
    // `MailImportSnapshot::outlook_source_possibility` (shared Rust), computed
    // by the wrapper: paints the picker's Outlook option and the Sign in with
    // Microsoft button.
    outlookAnswer: Possibility,
    sourceKindLabel: (ImportSourceKind) -> String,
    tlsModeLabel: (ImportTlsMode) -> String,
    onBack: () -> Unit,
    onSelectSourceKind: (ImportSourceKind) -> Unit,
    onSetTlsMode: (ImportTlsMode) -> Unit,
    onConnect: (ImportSourceKind, String, String, String, String) -> Unit,
    onSignInWithMicrosoft: (String) -> Unit,
    onToggleMailbox: (String) -> Unit,
    onScopeNext: (String, String) -> Unit,
    onPrev: () -> Unit,
    onStart: () -> Unit,
    onPause: () -> Unit,
    onResume: (String, String) -> Unit,
    onCancel: () -> Unit,
    onSkipRest: () -> Unit,
    onRestart: () -> Unit,
    onDismiss: () -> Unit,
    onForgetSource: () -> Unit,
    onSetImportDuplicates: (Boolean) -> Unit,
    onViewImported: () -> Unit,
    // A refused press's reason (Next off Scope, Start), for the page's
    // `error-message` (the wrapper's banner) — rule 6's second half.
    onRefuse: (String) -> Unit = {},
) {
    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        stringResource(R.string.mail_import_title),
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
            when (snapshot.step) {
                ImportStep.SOURCE -> SourceStep(snapshot, outlookAnswer, sourceKindLabel, tlsModeLabel, onSelectSourceKind, onSetTlsMode, onConnect, onSignInWithMicrosoft, onForgetSource)
                ImportStep.SCOPE -> ScopeStep(snapshot, onToggleMailbox, onSetImportDuplicates, onScopeNext, onPrev, onRefuse)
                ImportStep.CONFIRM -> ConfirmStep(snapshot, sourceKindLabel, onPrev, onStart, onRefuse)
                ImportStep.PROGRESS -> ProgressStep(snapshot, outlookAnswer, onSetTlsMode, tlsModeLabel, onSignInWithMicrosoft, onPause, onResume, onRestart, onDismiss, onCancel, onSkipRest)
                ImportStep.DONE -> DoneStep(snapshot, onViewImported)
            }
        }
    }
}

@Composable
private fun SourceStep(
    snapshot: MailImportSnapshot,
    outlookAnswer: Possibility,
    sourceKindLabel: (ImportSourceKind) -> String,
    tlsModeLabel: (ImportTlsMode) -> String,
    onSelectSourceKind: (ImportSourceKind) -> Unit,
    onSetTlsMode: (ImportTlsMode) -> Unit,
    onConnect: (ImportSourceKind, String, String, String, String) -> Unit,
    onSignInWithMicrosoft: (String) -> Unit,
    onForgetSource: () -> Unit,
) {
    // Page-local drafts — see the class docs on why these are not per-keystroke
    // dispatches. Keyed on nothing, so they survive every re-render of this step
    // (which is what keeps a failed connect's credentials on screen).
    var host by remember { mutableStateOf("") }
    var port by remember { mutableStateOf("") }
    var username by remember { mutableStateOf("") }
    // ONE buffer behind both the app-password and password fields: a given
    // provider shows exactly one of them, and it carries the same credential.
    var password by remember { mutableStateOf("") }

    val kind = snapshot.sourceKind
    val appPasswordKind = kind == ImportSourceKind.GMAIL || kind == ImportSourceKind.I_CLOUD
    val outlook = kind == ImportSourceKind.OUTLOOK
    val imapFieldsKind = kind == ImportSourceKind.GENERIC

    // Re-seed the host/port drafts from the snapshot's own value whenever the
    // picked kind actually CHANGES — `SelectSourceKind`'s provider preset
    // (shared Rust `apply_client_action`, never re-derived here) only exists
    // in the RE-PUBLISHED snapshot after the dispatch resolves. `LaunchedEffect`
    // alone fires on the FIRST composition too (there is no "previous" kind to
    // compare against), which would re-seed on every page open/hydrate — not a
    // kind change, and it broke `connectCarriesTheTypedSourceFormOut` by
    // pre-filling "993" before the test's own `performTextInput` typed into an
    // apparently-empty field. `previousKind` tracks the transition explicitly so
    // the effect is a no-op on mount. Never on every snapshot either: a
    // re-render mid-form (a failed Connect, a TLS-mode pick) must not clobber
    // what the user typed — apple's `syncDraftsFromSnapshot` shape.
    // Unconditional when a real change does fire — Generic has no preset of its
    // own, so it keeps whatever the previous kind painted, matching apple's own
    // accepted quirk.
    var previousKind by remember { mutableStateOf<ImportSourceKind?>(null) }
    // The source the account remembers (`mailbox-migration.md` § Credential
    // handling → *The remembered source*): the machine prefilled the Source step
    // from it, so this visit's drafts fill from the snapshot once — never over
    // what the user has typed — and empty when the user's Forget lands (tui:
    // `settings::apply_mail_import_snapshot`). The step leaves composition with
    // the visit, so `seeded` is per visit.
    var seeded by remember { mutableStateOf(false) }
    var wasRemembered by remember { mutableStateOf(false) }
    LaunchedEffect(snapshot.sourceRemembered) {
        if (snapshot.sourceRemembered && !seeded && username.isEmpty()) {
            host = snapshot.host
            port = snapshot.port.toString()
            username = snapshot.username
            seeded = true
        } else if (wasRemembered && !snapshot.sourceRemembered) {
            host = ""
            port = ""
            username = ""
            password = ""
        }
        wasRemembered = snapshot.sourceRemembered
    }
    LaunchedEffect(kind) {
        if (previousKind != null) {
            host = snapshot.host
            port = snapshot.port.toString()
        }
        previousKind = kind
    }

    Text(
        stringResource(R.string.mail_import_description),
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    Text(stringResource(R.string.mail_import_source_title), style = MaterialTheme.typography.titleMedium)
    Column(
        modifier = Modifier.testTag(Ids.MAIL_IMPORT_SOURCE_PICKER),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        SourceOption(ImportSourceKind.GMAIL, kind, sourceKindLabel, onSelectSourceKind)
        // Left out where the shared answer is absent: a build with no Microsoft
        // sign-in transport can never import from Outlook (rule 2).
        if (outlookAnswer.isShown) {
            SourceOption(ImportSourceKind.OUTLOOK, kind, sourceKindLabel, onSelectSourceKind)
        }
        SourceOption(ImportSourceKind.I_CLOUD, kind, sourceKindLabel, onSelectSourceKind)
        SourceOption(ImportSourceKind.GENERIC, kind, sourceKindLabel, onSelectSourceKind)
    }

    // Painted for every kind — nothing in ui.yaml scopes `source-username` to a
    // subset the way the other four are annotated. Outlook asks for the
    // Microsoft account's address, the XOAUTH2 user.
    OutlinedTextField(
        value = username,
        onValueChange = { username = it },
        label = {
            Text(
                stringResource(
                    if (outlook) R.string.mail_import_source_outlook_address_label
                    else R.string.mail_import_source_username_placeholder,
                ),
            )
        },
        singleLine = true,
        modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_IMPORT_SOURCE_USERNAME),
    )

    if (appPasswordKind) {
        val helpText = stringResource(
            if (kind == ImportSourceKind.GMAIL) {
                R.string.mail_import_source_app_password_help_gmail
            } else {
                R.string.mail_import_source_app_password_help_icloud
            }
        )
        OutlinedTextField(
            value = password,
            onValueChange = { password = it },
            label = { Text(stringResource(R.string.mail_import_source_app_password_label)) },
            singleLine = true,
            visualTransformation = PasswordVisualTransformation(),
            // The explanation rides the field as its `help` attribute too (the
            // bare `stateDescription` the bridge answers any name from), so
            // `get_attr(id, "help")` reads the same as on tui.
            modifier = Modifier.fillMaxWidth()
                .testTag(Ids.MAIL_IMPORT_SOURCE_APP_PASSWORD)
                .semantics { stateDescription = helpText },
        )
        Text(
            helpText,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }

    if (outlook) {
        MicrosoftSignIn(snapshot, outlookAnswer) { onSignInWithMicrosoft(username) }
    }

    if (imapFieldsKind) {
        OutlinedTextField(
            value = host,
            onValueChange = { host = it },
            label = { Text(stringResource(R.string.mail_import_source_host_placeholder)) },
            singleLine = true,
            modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_IMPORT_SOURCE_HOST),
        )
        OutlinedTextField(
            value = port,
            onValueChange = { port = it },
            label = { Text(stringResource(R.string.mail_import_source_port_placeholder)) },
            singleLine = true,
            modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_IMPORT_SOURCE_PORT),
        )
        Column(
            modifier = Modifier.testTag(Ids.MAIL_IMPORT_SOURCE_TLS_MODE),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            TlsOption(ImportTlsMode.IMPLICIT, snapshot.tlsMode, tlsModeLabel, onSetTlsMode)
            TlsOption(ImportTlsMode.START_TLS, snapshot.tlsMode, tlsModeLabel, onSetTlsMode)
        }
        OutlinedTextField(
            value = password,
            onValueChange = { password = it },
            label = { Text(stringResource(R.string.mail_import_source_password_placeholder)) },
            singleLine = true,
            visualTransformation = PasswordVisualTransformation(),
            modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_IMPORT_SOURCE_PASSWORD),
        )
    }

    // Painted for every provider while the account remembers a source.
    val forgetAnswer = askForm { mailImportForgetSourcePossibility(snapshot) }
    if (forgetAnswer.isShown) {
        OutlinedButton(
            onClick = { if (forgetAnswer.isPossible) onForgetSource() },
            enabled = forgetAnswer.isPossible,
            modifier = Modifier.testTag(Ids.MAIL_IMPORT_SOURCE_FORGET_BUTTON),
        ) { Text(stringResource(R.string.mail_import_source_forget_button)) }
    }

    // The Microsoft grant connects by itself — no Connect button beside it.
    if (!outlook) {
        Button(
            onClick = { onConnect(kind, host, port, username, password) },
            modifier = Modifier.testTag(Ids.MAIL_IMPORT_CONNECT_BUTTON),
        ) { Text(stringResource(R.string.mail_import_connect_button)) }
    }
}

/**
 * The Outlook source's Microsoft sign-in, painted from the shared [answer]: not
 * painted when absent; the button — inert beside the answer's reason while
 * blocked, and while a sign-in is in flight — then, once Microsoft has answered, the code and its address with
 * Open in browser. Shared by the Source step and an adopted session's Progress
 * step, which repaint the same ids.
 */
@Composable
private fun MicrosoftSignIn(snapshot: MailImportSnapshot, answer: Possibility, onSignIn: () -> Unit) {
    if (!answer.isShown) return
    val available = answer.isPossible
    val view = snapshot.microsoftSignin
    val inFlight = view != null && (
        view.state == MicrosoftSignInState.REQUESTING ||
            view.state == MicrosoftSignInState.WAITING ||
            view.state == MicrosoftSignInState.CONNECTING
        )
    OutlinedButton(
        onClick = onSignIn,
        enabled = available && !inFlight,
        modifier = Modifier.testTag(Ids.MAIL_IMPORT_SOURCE_OAUTH_BUTTON),
    ) { Text(stringResource(R.string.mail_import_source_oauth_button)) }
    if (!available) {
        DisabledControlReasonText(localized(answer.blockedReason))
        return
    }
    if (view != null && view.state == MicrosoftSignInState.WAITING && view.userCode.isNotEmpty()) {
        val context = LocalContext.current
        Text(
            stringResourceFmt(R.string.mail_import_microsoft_code_fmt, view.verificationUri, view.userCode),
            style = MaterialTheme.typography.bodyMedium,
            // The code and the address each ride alone as attributes — the
            // observables the cross-app journey reads (tui's `.attr("code", …)`).
            modifier = Modifier.testTag(Ids.MAIL_IMPORT_SOURCE_OAUTH_CODE).semantics {
                stateDescription = AutomationAttributePack.pack(
                    "code" to view.userCode,
                    "url" to view.verificationUri,
                )
            },
        )
        OutlinedButton(onClick = { UrlOpener.open(context, view.verificationUri) }) {
            Text(stringResource(R.string.mail_import_microsoft_open_browser))
        }
        Text(
            stringResource(R.string.mail_import_microsoft_waiting),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/**
 * The Source step's own credential field for the adopted session's provider,
 * painted on the Progress step under the same ids: the app password (Gmail,
 * iCloud), Generic's password with its port and connection security (the
 * session row records neither), or the Microsoft sign-in (Outlook — see
 * [MicrosoftSignIn]).
 */
@Composable
private fun ResumeCredentialFields(
    snapshot: MailImportSnapshot,
    outlookAnswer: Possibility,
    tlsModeLabel: (ImportTlsMode) -> String,
    onSetTlsMode: (ImportTlsMode) -> Unit,
    onSignInWithMicrosoft: () -> Unit,
    port: String,
    onPortChange: (String) -> Unit,
    password: String,
    onPasswordChange: (String) -> Unit,
) {
    val kind = snapshot.sourceKind
    val notice = if (kind == ImportSourceKind.OUTLOOK) {
        R.string.mail_import_resume_needs_microsoft
    } else {
        R.string.mail_import_resume_needs_password
    }
    Text(
        stringResource(notice),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    when (kind) {
        ImportSourceKind.GMAIL, ImportSourceKind.I_CLOUD -> OutlinedTextField(
            value = password,
            onValueChange = onPasswordChange,
            label = { Text(stringResource(R.string.mail_import_source_app_password_label)) },
            singleLine = true,
            visualTransformation = PasswordVisualTransformation(),
            modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_IMPORT_SOURCE_APP_PASSWORD),
        )
        ImportSourceKind.GENERIC -> {
            OutlinedTextField(
                value = port,
                onValueChange = onPortChange,
                label = { Text(stringResource(R.string.mail_import_source_port_placeholder)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_IMPORT_SOURCE_PORT),
            )
            Column(
                modifier = Modifier.testTag(Ids.MAIL_IMPORT_SOURCE_TLS_MODE),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                TlsOption(ImportTlsMode.IMPLICIT, snapshot.tlsMode, tlsModeLabel, onSetTlsMode)
                TlsOption(ImportTlsMode.START_TLS, snapshot.tlsMode, tlsModeLabel, onSetTlsMode)
            }
            OutlinedTextField(
                value = password,
                onValueChange = onPasswordChange,
                label = { Text(stringResource(R.string.mail_import_source_password_placeholder)) },
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_IMPORT_SOURCE_PASSWORD),
            )
        }
        ImportSourceKind.OUTLOOK -> MicrosoftSignIn(snapshot, outlookAnswer, onSignInWithMicrosoft)
    }
}

@Composable
private fun SourceOption(
    value: ImportSourceKind,
    selected: ImportSourceKind,
    label: (ImportSourceKind) -> String,
    onSelect: (ImportSourceKind) -> Unit,
) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        RadioButton(selected = value == selected, onClick = { onSelect(value) })
        Text(label(value))
    }
}

@Composable
private fun TlsOption(
    value: ImportTlsMode,
    selected: ImportTlsMode,
    label: (ImportTlsMode) -> String,
    onSelect: (ImportTlsMode) -> Unit,
) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        RadioButton(selected = value == selected, onClick = { onSelect(value) })
        Text(label(value))
    }
}

@Composable
private fun ScopeStep(
    snapshot: MailImportSnapshot,
    onToggleMailbox: (String) -> Unit,
    onSetImportDuplicates: (Boolean) -> Unit,
    onScopeNext: (String, String) -> Unit,
    onPrev: () -> Unit,
    onRefuse: (String) -> Unit,
) {
    val context = LocalContext.current
    var dateFrom by remember { mutableStateOf("") }
    // MB — the field's unit; the action takes bytes. Seeded from the machine
    // snapshot's own value (the default on a fresh wizard, what Next last
    // committed after a Back) so the value on screen is the value in force.
    var maxSizeMb by remember { mutableStateOf((snapshot.maxSizeBytes / (1024uL * 1024uL)).toString()) }

    Text(stringResource(R.string.mail_import_scope_title), style = MaterialTheme.typography.titleMedium)

    Column(modifier = Modifier.testTag(Ids.MAIL_IMPORT_SCOPE_MAILBOXES)) {
        Text(stringResource(R.string.mail_import_scope_mailboxes_label), style = MaterialTheme.typography.bodyMedium)
        if (snapshot.mailboxes.isEmpty()) {
            Text(
                stringResource(R.string.mail_import_scope_mailboxes_empty),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        } else {
            snapshot.mailboxes.forEach { box: SourceMailboxOption ->
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.testTag(Ids.MAIL_IMPORT_SCOPE_MAILBOX_ITEM),
                ) {
                    Checkbox(checked = box.selected, onCheckedChange = { onToggleMailbox(box.name) })
                    Text(box.name)
                }
            }
        }
    }

    OutlinedTextField(
        value = dateFrom,
        onValueChange = { dateFrom = it },
        label = { Text(stringResource(R.string.mail_import_scope_date_from_placeholder)) },
        singleLine = true,
        modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_IMPORT_SCOPE_DATE_FROM),
    )
    OutlinedTextField(
        value = maxSizeMb,
        onValueChange = { maxSizeMb = it },
        label = { Text(stringResource(R.string.mail_import_scope_max_size_label)) },
        singleLine = true,
        modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_IMPORT_SCOPE_MAX_SIZE),
    )
    // Informational only: no MailImportAction changes the destination mapping,
    // and the goal doc names no control for it either (§ Wizard steps step 3).
    Text(
        stringResource(R.string.mail_import_scope_mailbox_mapping_label),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.testTag(Ids.MAIL_IMPORT_SCOPE_MAILBOX_MAPPING),
    )

    // The advanced opt-out, off by default; its label carries the double-storage
    // warning itself (§ Don't do these) — never painted without it. The `state`
    // attribute reads the snapshot, never a click echo.
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .testTag(Ids.MAIL_IMPORT_SCOPE_IMPORT_DUPLICATES_TOGGLE)
            .toggleable(
                value = snapshot.importDuplicates,
                role = Role.Checkbox,
                onValueChange = onSetImportDuplicates,
            )
            .semantics { stateDescription = if (snapshot.importDuplicates) "on" else "off" },
    ) {
        Checkbox(checked = snapshot.importDuplicates, onCheckedChange = null)
        Text(stringResource(R.string.mail_import_scope_import_duplicates_label))
    }

    // The machine's own answer over the typed since-date draft (zero
    // mailboxes, a malformed date — `mailbox-migration.md` § Wizard steps),
    // painted and asked again at the press.
    val nextAnswer = askForm { mailImportNextPossibility(snapshot, dateFrom) }
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedButton(onClick = onPrev, modifier = Modifier.testTag(Ids.WIZARD_BACK_BUTTON)) {
            Text(stringResource(R.string.mail_import_back))
        }
        Button(
            onClick = { pressAsked(context, nextAnswer, onRefuse) { onScopeNext(dateFrom, maxSizeMb) } },
            enabled = nextAnswer.isPossible,
            modifier = Modifier.testTag(Ids.WIZARD_NEXT_BUTTON),
        ) { Text(stringResource(R.string.mail_import_next)) }
    }
    DisabledControlReasonText(localized(nextAnswer.blockedReason))
}

/** The shared elapsed time / time left of this session (`mailbox-migration.md` § Wizard steps steps 5–6). */
private fun importTiming(snapshot: MailImportSnapshot) = MailTransferText.timing(
    startedAt = snapshot.startedAt,
    lastProgressAt = snapshot.lastProgressAt,
    running = snapshot.sessionState == ImportSessionState.RUNNING,
    processed = snapshot.importedCount.toULong() + snapshot.skippedCount.toULong() +
        snapshot.erroredCount.toULong(),
    total = snapshot.totalCount.toULong(),
)

@Composable
private fun ConfirmStep(
    snapshot: MailImportSnapshot,
    sourceKindLabel: (ImportSourceKind) -> String,
    onPrev: () -> Unit,
    onStart: () -> Unit,
    onRefuse: (String) -> Unit,
) {
    val context = LocalContext.current
    // The Confirm estimate is the shared `selected_totals` sum (§ Wizard steps
    // step 4): messages and, when every selected mailbox was sized, roughly how
    // much data — never re-summed here.
    val totals = importSelectedTotals(snapshot)
    val source = sourceKindLabel(snapshot.sourceKind)
    val sizeBytes = totals.bytes
    Text(stringResource(R.string.mail_import_confirm_title), style = MaterialTheme.typography.titleMedium)
    Text(
        if (sizeBytes != null) {
            stringResourceFmt(
                R.string.mail_import_confirm_summary_sized_fmt,
                source,
                totals.mailboxes,
                totals.messages,
                localized(com.fauna.ffi.byteSize(sizeBytes)).orEmpty(),
            )
        } else {
            stringResourceFmt(
                R.string.mail_import_confirm_summary_fmt,
                source,
                totals.mailboxes,
                totals.messages,
            )
        },
        style = MaterialTheme.typography.bodyMedium,
        modifier = Modifier.testTag(Ids.MAIL_IMPORT_CONFIRM_SUMMARY),
    )
    // Start opens an import session on the nest (OnlineOnly); Back stays live.
    // It also waits on the scope's own answer, re-asked at the press
    // (`MailImportSnapshot::start_possibility`).
    val startGate = faunaGate("fauna.bridges.start_import_session")
    val startAnswer = askForm { mailImportStartPossibility(snapshot) }
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedButton(onClick = onPrev, modifier = Modifier.testTag(Ids.WIZARD_BACK_BUTTON)) {
            Text(stringResource(R.string.mail_import_back))
        }
        Button(
            onClick = { pressAsked(context, startAnswer, onRefuse, onStart) },
            enabled = startGate.enabled && startAnswer.isPossible,
            modifier = Modifier.testTag(Ids.MAIL_IMPORT_START_BUTTON)
                .settingsSearchTarget(Ids.MAIL_IMPORT_START_BUTTON, enabled = startGate.enabled && startAnswer.isPossible),
        ) {
            Text(stringResource(R.string.mail_import_start_button))
        }
    }
    DisabledControlReasonText(startGate.reason ?: localized(startAnswer.blockedReason))
}

@Composable
private fun ProgressStep(
    snapshot: MailImportSnapshot,
    outlookAnswer: Possibility,
    onSetTlsMode: (ImportTlsMode) -> Unit,
    tlsModeLabel: (ImportTlsMode) -> String,
    onSignInWithMicrosoft: (String) -> Unit,
    onPause: () -> Unit,
    onResume: (String, String) -> Unit,
    onRestart: () -> Unit,
    onDismiss: () -> Unit,
    onCancel: () -> Unit,
    onSkipRest: () -> Unit,
) {
    // A failed import is a record, not a run (`mailbox-migration.md` § A failed
    // import is a record the wizard shows until the user moves on): none of the
    // controls — nor the resume credential — applies, and its one control is
    // Dismiss.
    // Every control below is painted from its shared answer over the snapshot
    // (`MailImportSnapshot::{run_control,dismiss,restart,skip_rest}_possibility`);
    // a failed import is the run-control answer being absent.
    val runControl = askForm { mailImportRunControlPossibility(snapshot) }
    val dismissAnswer = askForm { mailImportDismissPossibility(snapshot) }
    val restartAnswer = askForm { mailImportRestartPossibility(snapshot) }
    val skipRestAnswer = askForm { mailImportSkipRestPossibility(snapshot) }
    val failed = !runControl.isShown
    // Page-local drafts for the credential a session adopted after a restart
    // asks for beside Resume (`MailImportSnapshot.resumeNeedsCredentials`,
    // § Resume protocol step 2). The port is seeded from the session when the
    // ask begins; the password is dropped once a Resume has used it.
    var port by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    val needsCredentials = snapshot.resumeNeedsCredentials && !failed
    LaunchedEffect(needsCredentials) {
        if (needsCredentials) port = snapshot.port.toString() else password = ""
    }
    Text(stringResource(R.string.mail_import_progress_title), style = MaterialTheme.typography.titleMedium)
    Text(
        MailTransferText.importProgress(
            LocalContext.current,
            stringResourceFmt(
                R.string.mail_import_progress_summary_fmt,
                snapshot.importedCount, snapshot.totalCount, snapshot.skippedCount, snapshot.erroredCount,
            ),
            importTiming(snapshot),
        ),
        style = MaterialTheme.typography.bodyMedium,
        modifier = Modifier.testTag(Ids.MAIL_IMPORT_PROGRESS_SUMMARY),
    )
    // Shared `fauna_core::format::quota_fraction` — the same zero-guarded,
    // clamped ratio every app's quota/progress bar uses (value-formatting.md
    // § Quota fraction), not a mail-import-specific hand-roll.
    val fraction = com.fauna.ffi.quotaFraction(snapshot.importedCount.toLong(), snapshot.totalCount.toLong())
    LinearProgressIndicator(
        progress = { fraction.toFloat() },
        // The bar's filled fraction is its `fraction` attribute, as on tui.
        modifier = Modifier.fillMaxWidth()
            .testTag(Ids.MAIL_IMPORT_PROGRESS_BAR)
            .semantics { stateDescription = String.format(java.util.Locale.ROOT, "%.4f", fraction) },
    )
    if (needsCredentials) {
        ResumeCredentialFields(
            snapshot, outlookAnswer, tlsModeLabel, onSetTlsMode,
            // An adopted session signs in with its own address.
            { onSignInWithMicrosoft("") },
            port, { port = it }, password, { password = it },
        )
    }
    if (failed) {
        val dismissGate = faunaFormGate(
            dismissAnswer,
            faunaGate("fauna.bridges.discard_import_session", enabled = dismissAnswer.isPossible),
        )
        if (dismissGate.shown) OutlinedButton(
            onClick = { if (dismissAnswer.isPossible) onDismiss() },
            enabled = dismissGate.enabled,
            colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
            modifier = Modifier.testTag(Ids.MAIL_IMPORT_DISMISS_BUTTON),
        ) {
            Text(stringResource(R.string.mail_import_dismiss_failed_button))
        }
        DisabledControlReasonText(dismissGate.reason)
    } else {
        // Each control drives an import-session row on the nest (OnlineOnly).
        val pauseGate = faunaFormGate(
            runControl,
            faunaGate("fauna.bridges.pause_import_session", enabled = runControl.isPossible),
        )
        val resumeGate = faunaFormGate(
            runControl,
            faunaGate("fauna.bridges.resume_import_session", enabled = runControl.isPossible),
        )
        val cancelGate = faunaFormGate(
            runControl,
            faunaGate("fauna.bridges.cancel_import_session", enabled = runControl.isPossible),
        )
        // The full-mailbox notice (`mailbox-migration.md` § Failure handling →
        // *Nest-side errors*): ask the admin then Resume, Skip the rest or Cancel.
        if (skipRestAnswer.isShown) {
            Text(
                stringResource(R.string.mail_import_quota_notice),
                style = MaterialTheme.typography.bodyMedium,
                modifier = Modifier.testTag(Ids.MAIL_IMPORT_QUOTA_NOTICE),
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedButton(
                onClick = { if (runControl.isPossible) onPause() },
                enabled = pauseGate.enabled,
                modifier = Modifier.testTag(Ids.MAIL_IMPORT_PAUSE_BUTTON),
            ) {
                Text(stringResource(R.string.mail_import_pause_button))
            }
            OutlinedButton(
                onClick = { if (runControl.isPossible) onResume(port, password) },
                enabled = resumeGate.enabled,
                modifier = Modifier.testTag(Ids.MAIL_IMPORT_RESUME_BUTTON),
            ) {
                Text(stringResource(R.string.mail_import_resume_button))
            }
            if (skipRestAnswer.isShown) {
                OutlinedButton(
                    onClick = { if (skipRestAnswer.isPossible) onSkipRest() },
                    enabled = resumeGate.enabled && skipRestAnswer.isPossible,
                    modifier = Modifier.testTag(Ids.MAIL_IMPORT_QUOTA_SKIP_REST_BUTTON),
                ) {
                    Text(stringResource(R.string.mail_import_quota_skip_rest_button))
                }
            }
            // Offered only while the shared machine holds a source mailbox the old
            // provider rebuilt (§ Resume protocol step 4); a Resume that starts the
            // mailbox over.
            if (restartAnswer.isShown) {
                OutlinedButton(
                    onClick = { if (restartAnswer.isPossible) onRestart() },
                    enabled = resumeGate.enabled && restartAnswer.isPossible,
                    modifier = Modifier.testTag(Ids.MAIL_IMPORT_RESTART_BUTTON),
                ) {
                    Text(stringResource(R.string.mail_import_restart_button))
                }
            }
            // Two-click confirm (`common.md` § Two-click confirm): Cancel
            // stops a running import, so it arms before it performs.
            val cancelArm = rememberTwoClickArm()
            OutlinedButton(
                onClick = { if (runControl.isPossible) cancelArm.press(onCancel) },
                enabled = cancelGate.enabled,
                colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
                modifier = Modifier.testTag(Ids.MAIL_IMPORT_CANCEL_BUTTON),
            ) {
                Text(
                    stringResource(
                        if (cancelArm.armed) R.string.common_confirm_q else R.string.mail_import_cancel_button,
                    ),
                )
            }
        }
        // One reason for the three controls: they gate on the same condition.
        DisabledControlReasonText(pauseGate.reason)
    }
    // Per-mailbox rows (indexed). The machine tracks only GLOBAL counts — no
    // per-mailbox breakdown exists on the snapshot the way export's does — so
    // each row shows its PLANNED message count, the tui lead's own
    // accurate-to-what-exists simplification.
    Text(
        stringResource(R.string.mail_import_error_log_title),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    Column(modifier = Modifier.testTag(Ids.MAIL_IMPORT_ERROR_LOG)) {
        snapshot.errorLog.forEach { line ->
            Text(line, style = MaterialTheme.typography.bodySmall)
        }
    }
    Column(modifier = Modifier.testTag(Ids.MAIL_IMPORT_MAILBOX_PROGRESS_LIST)) {
        // One row per mailbox the run takes, each with the shared machine's own
        // counts (`mailboxProgress`), worded by the one shared formatter.
        snapshot.mailboxProgress.forEach { row: ImportMailboxProgress ->
            Row(modifier = Modifier.fillMaxWidth().testTag(Ids.MAIL_IMPORT_MAILBOX_PROGRESS_LIST_ITEM)) {
                Text(
                    row.name,
                    modifier = Modifier.weight(1f).testTag(Ids.MAIL_IMPORT_MAILBOX_PROGRESS_LIST_ITEM_NAME),
                )
                Text(
                    localized(importMailboxProgressText(row)).orEmpty(),
                    modifier = Modifier.testTag(Ids.MAIL_IMPORT_MAILBOX_PROGRESS_LIST_ITEM_PROGRESS),
                )
            }
        }
    }
}

@Composable
private fun DoneStep(
    snapshot: MailImportSnapshot,
    onViewImported: () -> Unit,
) {
    // Review skipped is a view toggle, not a machine action: the skip log is
    // already on the snapshot. Page-local and re-seeded on every entry to Done
    // (the composable leaves composition with the step), the tui `show_skipped`
    // shape.
    var showSkipped by remember { mutableStateOf(false) }
    Text(stringResource(R.string.mail_import_done_title), style = MaterialTheme.typography.titleMedium)
    Text(
        MailTransferText.importDone(
            LocalContext.current,
            snapshot.importedCount, snapshot.skippedCount, snapshot.erroredCount,
            importTiming(snapshot),
        ),
        style = MaterialTheme.typography.bodyMedium,
        modifier = Modifier.testTag(Ids.MAIL_IMPORT_DONE_SUMMARY),
    )
    // Neither button is backed by a MailImportAction. View imported leaves the
    // wizard; Review skipped reveals the skip log below the card.
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Button(onClick = onViewImported, modifier = Modifier.testTag(Ids.MAIL_IMPORT_VIEW_IMPORTED_BUTTON)) {
            Text(stringResource(R.string.mail_import_view_imported_button))
        }
        OutlinedButton(onClick = { showSkipped = !showSkipped }, modifier = Modifier.testTag(Ids.MAIL_IMPORT_REVIEW_SKIPPED_BUTTON)) {
            Text(stringResource(R.string.mail_import_review_skipped_button))
        }
    }
    if (showSkipped) {
        Text(
            stringResource(R.string.mail_import_error_log_title),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Column(modifier = Modifier.testTag(Ids.MAIL_IMPORT_ERROR_LOG)) {
            snapshot.errorLog.forEach { line ->
                Text(line, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}
