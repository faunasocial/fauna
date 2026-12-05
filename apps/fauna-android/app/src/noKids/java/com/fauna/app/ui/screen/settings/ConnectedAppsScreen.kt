package com.fauna.app.ui.screen.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.navigation.NavController
import com.fauna.app.R
import com.fauna.app.ui.components.CopyButton
import com.fauna.app.ui.components.TokenSelect
import com.fauna.app.ui.components.DisabledControlReasonText
import com.fauna.app.ui.navigation.LocalAppMessages
import com.fauna.app.ui.util.AutomationAttributePack
import com.fauna.app.ui.util.SuppressScreenCapture
import com.fauna.app.ui.util.askForm
import com.fauna.app.ui.util.faunaFormGate
import com.fauna.app.ui.util.faunaGate
import com.fauna.app.ui.util.isPossible
import uniffi.fauna_core.Possibility
import com.fauna.app.ui.util.localized
import com.fauna.app.ui.util.resolveComposed
import com.fauna.app.ui.util.stringResourceFmt
import com.fauna.ffi.connectedAppsFactsSeparator
import com.fauna.ffi.connectedAppsLineSeparator
import com.fauna.ffi.connectedAppsOracleOpText
import com.fauna.ffi.connectedAppsRequestCardLines
import com.fauna.ffi.connectedAppsRequestInstallText
import com.fauna.ffi.connectedAppsRosterRowText
import com.fauna.app.ui.viewmodel.ConnectedAppsVM
import kotlinx.coroutines.launch
import social.fauna.generated.Ids
import uniffi.fauna_atproto_settings_machine.ConsentCardRow
import uniffi.fauna_client_connected_apps.BlockedAppRow
import uniffi.fauna_client_connected_apps.ConnectedAppRow
import uniffi.fauna_client_connected_apps.ConnectedAppsSnapshot
import uniffi.fauna_client_connected_apps.OracleRecord
import uniffi.fauna_client_connected_apps.PrincipalTrust
import uniffi.fauna_client_pair.TrustFolder
import uniffi.fauna_client_pair.TrustLens
import uniffi.fauna_client_pair.TrustScope
import uniffi.fauna_client_pair.principalGrantBoundNote
import uniffi.fauna_client_pair.historyLineText
import uniffi.fauna_client_pair.principalScopeLabels
import uniffi.fauna_client_pair.trustStatusLabel
import com.fauna.app.ui.util.resolveLocalized
import com.fauna.app.ui.controls.Button
import com.fauna.app.ui.controls.OutlinedButton
import com.fauna.app.ui.controls.OutlinedTextField
import com.fauna.app.ui.controls.TextButton

/**
 * The "Connected apps" Settings sub-page (`ui.yaml` page `connected-apps`;
 * `docs/goal/ui/connected-apps.md`; rail slot directly after Task delegation,
 * `settings.md` § Navigation model). Four regions, top to bottom:
 *
 * 1. **Requests** — the quiet-push tray: one built consent card per live
 *    request, with Approve / Decline / *Never show requests from this app*.
 *    Painted only while a request is live — never a "no requests" row, which
 *    would train the user to ignore the one place the anti-phishing check
 *    happens.
 * 2. **Connect an app** — the typed-code start: a code field and a submit.
 * 3. **The external-apps switch, then the roster** — the account's switch
 *    (`atproto-external-apps-enable`) at every integration level, then one row
 *    per connected app, Revoke with an inline confirm;
 *    a mail app-password row also carries its login, kind and secret controls.
 * 4. **Blocked apps** — one row per blocked client with Unblock; painted only
 *    while something is blocked.
 *
 * A paint shell over the shared `ConnectedAppsMachine` ([ConnectedAppsVM]): the
 * roster's composition, the scope words, the class badge key, *lasts-until* and
 * which verb revokes a row are all the machine's, so this file never picks a
 * revoke verb (a row's `key` is opaque) and never words a scope. The consent
 * card is the built card the AT Protocol page painted before the lift
 * (`atproto_settings_consent_*` wording unchanged) — one card, a new start,
 * never a second one.
 *
 * **The lift.** The AT Protocol page's consent card and connected-app rows, the
 * Nostr page's bunker rows and the Mail & Calendar page's app-password rows
 * render HERE and no longer on their old pages — a row moves, it is never
 * shown twice (`connected-apps.md` § Architectural rules). Reference painter:
 * tui `apps/fauna-tui/src/settings/connected_apps.rs`.
 *
 * Stateless [ConnectedAppsContent] is split out for the Robolectric harness
 * (mirrors [TaskDelegationContent]); this wrapper is what the NavHost mounts.
 * `page-heading` is the TopAppBar title, `error-message` the global
 * MessageBanner — fed from the snapshot's own `error`.
 */
@Composable
fun ConnectedAppsScreen(
    navController: NavController,
    vm: ConnectedAppsVM = hiltViewModel(),
) {
    val snapshot by vm.snapshot.collectAsState()
    val code by vm.code.collectAsState()
    val revokeArmed by vm.revokeArmed.collectAsState()
    val revealed by vm.revealed.collectAsState()
    val appMessages = LocalAppMessages.current

    // Rows are nest state read on every open (a quiet push raises no event), so
    // every visit re-reads — and starts unread.
    LaunchedEffect(Unit) { vm.visit() }
    val error = localized(snapshot?.error)
    LaunchedEffect(error) { error?.let { appMessages.showError(it) } }
    // A press the page refused (the switch asked before the read) says why
    // on the same `error-message`.
    val refusal by vm.refusalMessage.collectAsState()
    LaunchedEffect(refusal) { refusal?.let { appMessages.showError(it) } }
    // The switch's answer over this snapshot — painted from, and asked again
    // by [ConnectedAppsVM.toggleExternalApps].
    val externalAppsAnswer = remember(snapshot) {
        askForm { ConnectedAppsVM.externalAppsAnswer(snapshot) }
    }

    ConnectedAppsContent(
        snapshot = snapshot,
        code = code,
        revokeArmed = revokeArmed,
        revealed = revealed,
        onBack = { navController.popBackStack() },
        onOpenSettingsCard = { navController.navigate("bridges") },
        onCodeChange = vm::setCode,
        onSubmitCode = vm::submitCode,
        onResolveRequest = vm::resolveRequest,
        onBlockRequest = vm::blockRequest,
        onSetFolder = vm::setFolder,
        onUnblock = vm::unblock,
        // The VM writes the flip of the snapshot's confirmed value.
        onSetExternalAppsEnabled = { vm.toggleExternalApps() },
        externalAppsAnswer = externalAppsAnswer,
        onSetLens = vm::setLens,
        onToggleRecord = vm::toggleRecord,
        onArmRevoke = vm::armRevoke,
        onConfirmRevoke = vm::confirmRevoke,
        onCancelRevoke = vm::cancelRevoke,
        onToggleReveal = vm::toggleReveal,
        readSecret = vm::readSecret,
        resolveUsername = vm::resolveUsername,
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConnectedAppsContent(
    snapshot: ConnectedAppsSnapshot?,
    code: String,
    revokeArmed: String?,
    revealed: Map<String, String>,
    onBack: () -> Unit,
    onCodeChange: (String) -> Unit,
    onSubmitCode: () -> Unit,
    onResolveRequest: (consentIdHex: String, approved: Boolean) -> Unit,
    onBlockRequest: (consentIdHex: String) -> Unit,
    onUnblock: (clientId: String) -> Unit,
    onSetExternalAppsEnabled: (Boolean) -> Unit,
    // The trust facet's lens pair on a principal row (page-local, no nest call).
    onSetLens: (key: String, lens: TrustLens) -> Unit = { _, _ -> },
    // A served principal's record: its open control opens and closes it
    // (`connected-apps.md` § Layout & flow, region 3).
    onToggleRecord: (key: String) -> Unit = {},
    onArmRevoke: (key: String) -> Unit,
    onConfirmRevoke: (key: String) -> Unit,
    onCancelRevoke: () -> Unit,
    onToggleReveal: (key: String) -> Unit,
    // The on-demand secret read, for Copy: the secret reaches the clipboard
    // without being painted on a screen someone else can read.
    readSecret: suspend (key: String) -> String?,
    // `resolve_mua_username` over UniFFI — shared Rust resolved everything but
    // `{handle}`, so the paint is one substitution and never a locally built
    // address. Injected so Content stays FFI-free for the Robolectric harness.
    resolveUsername: (String) -> String,
    // `fauna_core::format::format_unix_local_ms` over UniFFI (the one shared
    // timestamp wording — `YYYY-MM-DD HH:MM`, local), injected for the same reason.
    formatTime: (Long) -> String = { ms -> com.fauna.ffi.formatUnixLocalMs(ms) },
    // A hosted plugin's row links to its settings card on the Bridges page
    // (`connected-apps-item-settings-link`).
    onOpenSettingsCard: () -> Unit = {},
    // A pick on a bare folder card's picker (page-local, no nest call).
    onSetFolder: (consentIdHex: String, id: Long) -> Unit = { _, _ -> },
    // `atproto-external-apps-enable`'s answer (`ConnectedAppsVM.externalAppsAnswer`,
    // the shared `external_apps_possibility`); the default is for the
    // stateless harness only.
    externalAppsAnswer: Possibility = Possibility.Possible,
) {
    // security.md § On-screen secret exposure, rule 2: a minted, revocable
    // secret suppresses capture for exactly the reveal window. The guard
    // refcounts, so two revealed rows hold it once.
    if (revealed.isNotEmpty()) {
        SuppressScreenCapture()
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        stringResource(R.string.connected_apps_title),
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
        },
    ) { padding ->
        Column(
            modifier = Modifier
                .padding(padding)
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(16.dp)
                .testTag(Ids.CONNECTED_APPS),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                stringResource(R.string.connected_apps_description),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            // ── 1. Requests — only while a request is live ──
            val requests = snapshot?.requests.orEmpty()
            if (requests.isNotEmpty()) {
                SectionHeading(R.string.connected_apps_requests_heading)
                requests.forEach { request ->
                    RequestCard(request, onResolveRequest, onBlockRequest, onSetFolder)
                }
            }

            // ── 2. Connect an app ──
            SectionHeading(R.string.connected_apps_connect_heading)
            Text(
                stringResource(R.string.connected_apps_connect_hint),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            OutlinedTextField(
                value = code,
                onValueChange = onCodeChange,
                placeholder = { Text(stringResource(R.string.connected_apps_connect_placeholder)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth().testTag(Ids.CONNECTED_APPS_CONNECT_CODE),
            )
            // Typing a code claims a live, minutes-long request on the nest, so the
            // submit is an online-only commit; the field itself is a buffer and
            // stays live.
            val connectGate = faunaGate("fauna.oauth.consent.lookup_code")
            Button(
                onClick = onSubmitCode,
                enabled = code.isNotBlank() && connectGate.enabled,
                modifier = Modifier.testTag(Ids.CONNECTED_APPS_CONNECT_SUBMIT),
            ) {
                Text(stringResource(R.string.connected_apps_connect_submit))
            }
            DisabledControlReasonText(connectGate.reason)

            // ── 3. The external-apps switch, then the roster it pauses ──
            // At every integration level (`connected-apps.md` § Layout & flow).
            // Rendered and bound to the snapshot's own answer — an absent
            // snapshot paints the flag's default, ON — never a local guess, but
            // not live before the read returns (`externalAppsAnswer`: still
            // loading), so that default is never written back as a choice. A
            // dispatch-on-change toggle IS the commit, so the switch itself
            // declares its offline gate too; the answer's reason wins.
            val externalAppsGate = faunaFormGate(
                externalAppsAnswer,
                faunaGate(
                    "fauna.bridges.atproto.set_external_apps_enabled",
                    enabled = externalAppsAnswer.isPossible,
                ),
            )
            val externalAppsOn = snapshot?.externalAppsOff != true
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    stringResource(R.string.atproto_settings_external_apps_toggle),
                    modifier = Modifier.weight(1f),
                )
                if (externalAppsGate.shown) {
                    Switch(
                        checked = externalAppsOn,
                        onCheckedChange = onSetExternalAppsEnabled,
                        enabled = externalAppsGate.enabled,
                        modifier = Modifier.testTag(Ids.ATPROTO_EXTERNAL_APPS_ENABLE)
                            .settingsSearchTarget(Ids.ATPROTO_EXTERNAL_APPS_ENABLE, enabled = externalAppsGate.enabled),
                    )
                }
            }
            DisabledControlReasonText(externalAppsGate.reason)
            Text(
                stringResource(R.string.atproto_settings_external_apps_hint),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            SectionHeading(R.string.connected_apps_roster_heading)
            // The three-state list: nothing until THIS visit's roster read has
            // returned, then either rows or the empty state (`ui/README.md`
            // § List pages).
            if (snapshot?.loaded == true) {
                if (snapshot.principals.isEmpty()) {
                    Text(
                        stringResource(R.string.connected_apps_empty),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.testTag(Ids.CONNECTED_APPS_EMPTY),
                    )
                }
                snapshot.principals.forEach { row ->
                    RosterRow(
                        row = row,
                        armed = revokeArmed == row.key,
                        onSetLens = onSetLens,
                        record = snapshot.record?.takeIf { it.key == row.key },
                        onToggleRecord = onToggleRecord,
                        formatTime = formatTime,
                        revealedSecret = revealed[row.key],
                        onArmRevoke = onArmRevoke,
                        onConfirmRevoke = onConfirmRevoke,
                        onCancelRevoke = onCancelRevoke,
                        onToggleReveal = onToggleReveal,
                        readSecret = readSecret,
                        resolveUsername = resolveUsername,
                        onOpenSettingsCard = onOpenSettingsCard,
                    )
                }
            }

            // ── 4. Blocked apps — only while something is blocked ──
            val blocked = snapshot?.blocked.orEmpty()
            if (blocked.isNotEmpty()) {
                SectionHeading(R.string.connected_apps_blocked_heading)
                Text(
                    stringResource(R.string.connected_apps_blocked_hint),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                blocked.forEach { BlockedRow(it, onUnblock, formatTime) }
            }
        }
    }
}

@Composable
private fun SectionHeading(res: Int) {
    Text(stringResource(res), style = MaterialTheme.typography.titleSmall)
}

/**
 * One `connected-apps-request-card`: a third-party app is asking to act for this
 * account and is waiting for the answer — the built consent card, moved here
 * from the AT Protocol page with its wording unchanged. Every request the nest
 * lists is painted, an unhinted browser request included (listed to every
 * account by design — the binding code is the user's check).
 *
 * Three things render, each load-bearing: **who is asking** — the *resolved*
 * `clientName` plus `clientId` **verbatim** (never a logo: `logo_uri` never
 * crosses to the app at all, since loading an attacker-named URL here would
 * disclose the user's address to whoever published the client's metadata
 * document); **what it wants** — one line per `scopeDescriptions` entry, worded
 * by the shared `authz::describe_scope` the browser's own consent page renders
 * from (never re-worded here), with the permission set's provenance after the
 * effective list rather than instead of it; **the binding code** — minted by the
 * nest, so this value and the browser's have one origin. The code's raw value
 * rides the node's `stateDescription` (this app's one string-attribute carrier,
 * `AutomationSemantics.attrValue`), so a test compares the VALUE, never the
 * localized prose beside it.
 *
 * ⚠ Both answer controls render unconditionally — **never gated on how close
 * the request is to expiring**: a resolution is reported even past
 * `expires_at`, and the row carries no timestamp to check against, which is
 * what keeps that ruling structural rather than remembered.
 */
@Composable
private fun RequestCard(
    request: ConsentCardRow,
    onResolve: (consentIdHex: String, approved: Boolean) -> Unit,
    onBlock: (consentIdHex: String) -> Unit,
    onSetFolder: (consentIdHex: String, id: Long) -> Unit,
) {
    Card(modifier = Modifier.fillMaxWidth().testTag(Ids.CONNECTED_APPS_REQUEST_CARD)) {
        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            // The card's lines are composed once in shared Rust
            // (`compose::request_card_lines`): the heading, who is asking, the
            // scopes heading and its bullets, the permission sets, then what the
            // approve ends besides granting (a key replacement's line). Only the
            // type ramp is the shell's: heading, who, then the body lines.
            val context = LocalContext.current
            val lines = remember(request) {
                connectedAppsRequestCardLines(request).map { resolveComposed(context, it) }
            }
            lines.forEachIndexed { i, line ->
                Text(
                    line,
                    style = when (i) {
                        0 -> MaterialTheme.typography.titleSmall
                        1 -> MaterialTheme.typography.bodyMedium
                        else -> MaterialTheme.typography.bodySmall
                    },
                )
            }
            // An admin's hosted-plugin install card: what approving would run on
            // the nest, one leaf per fact (`compose::request_install_text`), between
            // the scopes and the binding code.
            val install = remember(request) { connectedAppsRequestInstallText(request) }
            if (install != null) {
                val separator = connectedAppsLineSeparator()
                val joined = { lines: List<uniffi.fauna_core.ComposedText> ->
                    lines.joinToString(separator) { resolveComposed(context, it) }
                }
                Text(
                    resolveComposed(context, install.heading),
                    style = MaterialTheme.typography.titleSmall,
                    modifier = Modifier.testTag(Ids.CONNECTED_APPS_REQUEST_INSTALL),
                )
                // The admin framing line: untagged, absent on a bind card.
                install.framing?.let {
                    Text(resolveComposed(context, it), style = MaterialTheme.typography.bodySmall)
                }
                Text(
                    resolveComposed(context, install.form),
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier
                        .testTag(Ids.CONNECTED_APPS_REQUEST_INSTALL_FORM)
                        .semantics { stateDescription = request.install?.executionForm.orEmpty() },
                )
                Text(
                    resolveComposed(context, install.publisher),
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.testTag(Ids.CONNECTED_APPS_REQUEST_INSTALL_PUBLISHER),
                )
                Text(
                    resolveComposed(context, install.digest),
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.testTag(Ids.CONNECTED_APPS_REQUEST_INSTALL_DIGEST),
                )
                Text(
                    joined(install.kinds),
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.testTag(Ids.CONNECTED_APPS_REQUEST_INSTALL_KINDS),
                )
                Text(
                    joined(install.hosts),
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.testTag(Ids.CONNECTED_APPS_REQUEST_INSTALL_HOSTS),
                )
                Text(
                    joined(install.settings),
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.testTag(Ids.CONNECTED_APPS_REQUEST_INSTALL_SETTINGS),
                )
            }
            // The card's folder picker (`connected-apps-request-folder`): present
            // exactly on a card carrying a bare folder-plane scope. The tokens are
            // the folders' row ids in decimal, the labels their names; nothing is
            // selected until the user chooses. A card with no eligible folder
            // paints the picker with no option and says why in its own text.
            val picker = request.folderPicker
            if (picker != null) {
                picker.noneEligible?.let {
                    Text(resolveLocalized(context, it).orEmpty(), style = MaterialTheme.typography.bodySmall)
                }
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(stringResource(R.string.atproto_settings_consent_folder_label))
                    TokenSelect(
                        testTagValue = Ids.CONNECTED_APPS_REQUEST_FOLDER,
                        selected = picker.chosen?.toString().orEmpty(),
                        options = picker.options.map { it.id.toString() to it.name },
                        onSelect = { token -> token.toLongOrNull()?.let { onSetFolder(request.consentIdHex, it) } },
                    )
                    if (picker.chosen == null) {
                        Text(
                            stringResource(R.string.atproto_settings_consent_folder_prompt),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
            // A bare folder card is approvable only once a folder is chosen.
            val approvable = picker == null || picker.chosen != null
            Text(
                stringResourceFmt(R.string.atproto_settings_consent_code, request.code),
                modifier = Modifier
                    .testTag(Ids.CONNECTED_APPS_REQUEST_CODE)
                    .semantics { stateDescription = request.code },
                style = MaterialTheme.typography.bodyLarge,
            )
            Text(
                stringResource(R.string.atproto_settings_consent_code_hint),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            // ONE verdict for the pair: both outcomes are the SAME wire call with a
            // different boolean, so they issue one kind and carry one reason. Deny is
            // not a local dismiss — the waiting browser only gets a clean refusal
            // once the answer reaches the nest, which is why the "no" gates
            // alongside the "yes".
            val resolveGate = faunaGate("fauna.bridges.atproto.resolve_consent")
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(
                    onClick = { onResolve(request.consentIdHex, true) },
                    enabled = resolveGate.enabled && approvable,
                    modifier = Modifier.testTag(Ids.CONNECTED_APPS_REQUEST_APPROVE),
                ) {
                    Text(stringResource(R.string.atproto_settings_consent_approve_button))
                }
                OutlinedButton(
                    onClick = { onResolve(request.consentIdHex, false) },
                    enabled = resolveGate.enabled,
                    colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
                    modifier = Modifier.testTag(Ids.CONNECTED_APPS_REQUEST_DECLINE),
                ) {
                    Text(stringResource(R.string.atproto_settings_consent_deny_button))
                }
            }
            DisabledControlReasonText(resolveGate.reason)
            val blockGate = faunaGate("fauna.oauth.consent.block_client")
            TextButton(
                onClick = { onBlock(request.consentIdHex) },
                enabled = blockGate.enabled,
                modifier = Modifier.testTag(Ids.CONNECTED_APPS_REQUEST_BLOCK),
            ) {
                Text(stringResource(R.string.connected_apps_block))
            }
            DisabledControlReasonText(blockGate.reason)
        }
    }
}

/**
 * One `connected-apps-item` roster row. The joined description is the item's own
 * text (the `nostr-bunker-app-item` shape — ui.yaml mints no per-field leaves for
 * the columns every row has), declared on the tagged column rather than merged
 * from descendants, which would fold the leaves' tags into this node; a mail
 * app password's own leaves and the Revoke controls are its children.
 *
 * A burned row (the identity-succession burn) has no leaf of its own: its
 * `Access revoked` words sit directly under the name and the item carries a
 * `revoked="true"` attr (`stateDescription`) the tests read.
 */
@Composable
private fun RosterRow(
    row: ConnectedAppRow,
    armed: Boolean,
    onSetLens: (String, TrustLens) -> Unit,
    record: OracleRecord?,
    onToggleRecord: (String) -> Unit,
    formatTime: (Long) -> String,
    revealedSecret: String?,
    onArmRevoke: (String) -> Unit,
    onConfirmRevoke: (String) -> Unit,
    onCancelRevoke: () -> Unit,
    onToggleReveal: (String) -> Unit,
    readSecret: suspend (String) -> String?,
    resolveUsername: (String) -> String,
    onOpenSettingsCard: () -> Unit,
) {
    val name = localized(row.name) ?: row.name.key
    val mailBurned = row.mail?.revoked == true
    val burned = mailBurned || row.signerBurned
    // The whole row's text is composed once in shared Rust
    // (`compose::roster_row_text`): the head with its class badge, the burned
    // state, the publisher, the scopes, the permission sets, the oracle summary,
    // then the facts the app joins as the last line. This shell resolves each
    // through its string table and paints; it words nothing.
    val context = LocalContext.current
    val composed = remember(row) { connectedAppsRosterRowText(row) }
    val separator = remember { connectedAppsFactsSeparator() }
    val lines = remember(composed) { composed.lines.map { resolveComposed(context, it) } }
    val facts = remember(composed) { composed.facts.joinToString(separator) { resolveComposed(context, it) } }
    val head = lines.first()
    // The burned line sits directly under the head, when there is one.
    val burnedLine = if (burned) lines.getOrNull(1) else null
    val body = lines.drop(if (burned) 2 else 1)
    val itemText = (lines + facts).joinToString("\n")

    Card(modifier = Modifier.fillMaxWidth()) {
        Column(
            modifier = Modifier
                .padding(12.dp)
                .fillMaxWidth()
                .testTag(Ids.CONNECTED_APPS_ITEM)
                .semantics {
                    text = AnnotatedString(itemText)
                    // Three attributes (`revoked`, `oracle_ops`, `status`) ride
                    // the one stateDescription, so they are always packed; an
                    // empty `revoked` or `oracle_ops` reads as not set (the
                    // latter present exactly on a row the oracle served).
                    stateDescription = AutomationAttributePack.pack(
                        "revoked" to if (burned) "true" else "",
                        "oracle_ops" to (row.oracle?.opsInWindow?.toString() ?: ""),
                        "status" to when {
                            row.paused -> "paused"
                            row.connected -> "connected"
                            else -> "not_connected"
                        },
                    )
                },
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(head, style = MaterialTheme.typography.titleSmall)
            burnedLine?.let {
                Text(
                    it,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                )
            }
            body.forEach { Text(it, style = MaterialTheme.typography.bodySmall) }
            // A hosted plugin's row links to its settings card; the shared
            // composition says which rows (`opens_settings_card`).
            if (composed.opensSettingsCard) {
                TextButton(
                    onClick = onOpenSettingsCard,
                    modifier = Modifier.testTag(Ids.CONNECTED_APPS_ITEM_SETTINGS_LINK),
                ) {
                    Text(stringResource(R.string.connected_apps_settings_link))
                }
            }
            Text(
                facts,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            row.mail?.let { mail -> MailLeaves(row.key, mail, revealedSecret, onToggleReveal, readSecret, resolveUsername) }

            // The record's open control, on a row the oracle served — never an
            // app-password session's (the shared composition's `opens_record`).
            if (composed.opensRecord) {
                OracleRecordLeaves(row.key, record, onToggleRecord)
            }

            // The trust facet, after the row's own leaves and before its Revoke;
            // absent (never an empty state) on a row that holds none.
            row.trust?.let { trust -> TrustFacet(row.key, trust, onSetLens, formatTime) }

            if (armed) {
                Text(
                    stringResourceFmt(R.string.connected_apps_revoke_prompt, name),
                    style = MaterialTheme.typography.bodySmall,
                )
                // The confirm is the commit. A mail app password's revoke is a
                // write to this client's own config (offline-safe — the same
                // ruling the Mail & Calendar page's revoke carried), so only the
                // nest-side verbs the machine picks for every other row gate.
                val revokeGate = faunaGate("fauna.principals.revoke")
                val revokeEnabled = row.mail != null || revokeGate.enabled
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(
                        onClick = { onConfirmRevoke(row.key) },
                        enabled = revokeEnabled,
                        colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
                        modifier = Modifier.testTag(Ids.CONNECTED_APPS_ITEM_REVOKE_CONFIRM),
                    ) {
                        Text(stringResource(R.string.connected_apps_revoke_confirm))
                    }
                    TextButton(
                        onClick = onCancelRevoke,
                        modifier = Modifier.testTag(Ids.CONNECTED_APPS_ITEM_REVOKE_CANCEL),
                    ) {
                        Text(stringResource(R.string.connected_apps_revoke_cancel))
                    }
                }
                if (row.mail == null) DisabledControlReasonText(revokeGate.reason)
            } else {
                OutlinedButton(
                    onClick = { onArmRevoke(row.key) },
                    colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
                    modifier = Modifier.testTag(Ids.CONNECTED_APPS_ITEM_REVOKE),
                ) {
                    Text(stringResource(R.string.connected_apps_revoke))
                }
            }
        }
    }
}

/**
 * A served principal's record (`connected-apps.md` § Layout & flow, region 3):
 * the open control, then — while this row's record is open and its read has
 * returned — the list, newest first, or its empty state. Each operation's words
 * are shared Rust's (`connectedAppsOracleOpText`, `compose::oracle_op_text`);
 * its class rides verbatim as the item's `class` value. The record is the
 * machine's read, never kept here. Reference painter: tui's
 * `oracle_record_elements`.
 */
@Composable
private fun OracleRecordLeaves(
    key: String,
    record: OracleRecord?,
    onToggleRecord: (String) -> Unit,
) {
    val context = LocalContext.current
    TextButton(
        onClick = { onToggleRecord(key) },
        modifier = Modifier.testTag(Ids.CONNECTED_APPS_ORACLE_OPEN),
    ) {
        Text(
            stringResource(
                if (record != null) R.string.connected_apps_oracle_close else R.string.connected_apps_oracle_open,
            ),
        )
    }
    if (record == null || !record.loaded) return
    Column(
        modifier = Modifier.testTag(Ids.CONNECTED_APPS_ORACLE_LIST),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        record.ops.forEach { op ->
            Text(
                resolveComposed(context, connectedAppsOracleOpText(op)),
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier
                    .testTag(Ids.CONNECTED_APPS_ORACLE_OP)
                    .semantics { stateDescription = op.`class` },
            )
        }
    }
    if (record.ops.isEmpty()) {
        Text(
            stringResource(R.string.connected_apps_oracle_empty),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.testTag(Ids.CONNECTED_APPS_ORACLE_EMPTY),
        )
    }
}

/**
 * A principal's trust facet (`connected-apps.md` § The trust facet and history
 * lens): the per-row Now / History lens over its keys, reusing the Nests page's
 * `nest-trust-*` ids inside the row. No renew and no per-grant revoke — the
 * row's one Revoke is the participant's. Every word is shared Rust
 * (`principalScopeLabels`, `trustStatusLabel(_, false)`, `principalGrantBoundNote`,
 * `historyLineText`); instants are epoch seconds. Reference painter: tui's
 * `push_trust_facet`.
 */
@Composable
private fun TrustFacet(
    key: String,
    trust: PrincipalTrust,
    onSetLens: (String, TrustLens) -> Unit,
    formatTime: (Long) -> String,
) {
    val context = LocalContext.current
    fun scopeLine(scope: List<TrustScope>, folder: TrustFolder?): String =
        principalScopeLabels(scope, folder).joinToString("; ") { resolveLocalized(context, it).orEmpty() }

    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            val nowSelected = trust.lens == TrustLens.NOW
            Button(
                onClick = { onSetLens(key, TrustLens.NOW) },
                colors = if (nowSelected) ButtonDefaults.buttonColors() else ButtonDefaults.outlinedButtonColors(),
                modifier = Modifier.testTag(Ids.NEST_TRUST_VIEW_NOW),
            ) { Text(stringResource(R.string.nests_view_now)) }
            Button(
                onClick = { onSetLens(key, TrustLens.HISTORY) },
                colors = if (!nowSelected) ButtonDefaults.buttonColors() else ButtonDefaults.outlinedButtonColors(),
                modifier = Modifier.testTag(Ids.NEST_TRUST_VIEW_HISTORY),
            ) { Text(stringResource(R.string.nests_view_history)) }
        }
        when (trust.lens) {
            TrustLens.NOW ->
                if (trust.grants.isEmpty()) {
                    Text(
                        stringResource(R.string.connected_apps_trust_empty),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.testTag(Ids.NEST_TRUST_EMPTY),
                    )
                } else {
                    Column(
                        modifier = Modifier.testTag(Ids.NEST_TRUST_GRANT_LIST),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        trust.grants.forEach { grant ->
                            Card(modifier = Modifier.fillMaxWidth().testTag(Ids.NEST_TRUST_GRANT_ITEM)) {
                                Column(
                                    modifier = Modifier.padding(12.dp),
                                    verticalArrangement = Arrangement.spacedBy(4.dp),
                                ) {
                                    Text(
                                        scopeLine(grant.scope, grant.folder),
                                        style = MaterialTheme.typography.titleSmall,
                                        modifier = Modifier.testTag(Ids.NEST_TRUST_GRANT_SCOPE),
                                    )
                                    Text(
                                        stringResourceFmt(R.string.nests_lasts_until, formatTime(grant.lastsUntil * 1000)),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.testTag(Ids.NEST_TRUST_GRANT_LASTS_UNTIL),
                                    )
                                    Text(
                                        resolveLocalized(context, trustStatusLabel(grant.liveness, false)).orEmpty(),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.testTag(Ids.NEST_TRUST_GRANT_STATUS),
                                    )
                                    Text(
                                        resolveLocalized(context, principalGrantBoundNote()).orEmpty(),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.testTag(Ids.NEST_TRUST_GRANT_BOUND_NOTE),
                                    )
                                }
                            }
                        }
                    }
                }
            TrustLens.HISTORY ->
                Column(
                    modifier = Modifier.testTag(Ids.NEST_TRUST_HISTORY_LIST),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    trust.history.forEach { h ->
                        Text(
                            resolveLocalized(
                                context,
                                historyLineText(h.kind, scopeLine(h.scope, h.folder), formatTime(h.at * 1000)),
                            ).orEmpty(),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.testTag(Ids.NEST_TRUST_HISTORY_ITEM),
                        )
                    }
                }
        }
    }
}

/**
 * The leaves only a mail app-password row carries: kind, login (+ copy) and the
 * secret (+ reveal, copy). ⚠ The hidden secret's text MUST stay EMPTY: the
 * cross-app driver polls it until it turns non-empty and returns that AS the
 * secret, so a mask would pass the reveal test without the on-demand read ever
 * running. The leaf is therefore always present, and only a revealed one holds
 * words.
 */
@Composable
private fun MailLeaves(
    key: String,
    mail: uniffi.fauna_client_connected_apps.MailAppPassword,
    revealedSecret: String?,
    onToggleReveal: (String) -> Unit,
    readSecret: suspend (String) -> String?,
    resolveUsername: (String) -> String,
) {
    val scope = rememberCoroutineScope()
    val clipboard = LocalClipboardManager.current
    val username = resolveUsername(mail.muaUsername)
    Text(
        localized(mail.kind) ?: mail.kind.key,
        style = MaterialTheme.typography.bodySmall,
        modifier = Modifier.testTag(Ids.CONNECTED_APPS_ITEM_TYPE),
    )
    Row(verticalAlignment = androidx.compose.ui.Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            username,
            style = MaterialTheme.typography.bodySmall,
            modifier = Modifier.weight(1f).testTag(Ids.CONNECTED_APPS_ITEM_USERNAME),
        )
        CopyButton(
            testTag = Ids.CONNECTED_APPS_ITEM_COPY_USERNAME,
            text = username,
            label = stringResource(R.string.settings_mail_copy_username),
            outlined = false,
        )
    }
    Row(verticalAlignment = androidx.compose.ui.Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            revealedSecret.orEmpty(),
            style = MaterialTheme.typography.bodySmall,
            modifier = Modifier.weight(1f).testTag(Ids.CONNECTED_APPS_ITEM_SECRET),
        )
        TextButton(
            onClick = { onToggleReveal(key) },
            modifier = Modifier.testTag(Ids.CONNECTED_APPS_ITEM_REVEAL_SECRET),
        ) {
            Text(
                if (revealedSecret != null) stringResource(R.string.settings_mail_hide_secret)
                else stringResource(R.string.settings_mail_reveal_secret),
            )
        }
        // Copy is independent of the reveal toggle: the secret is read on demand
        // at click time, so the text-to-copy is not known up front.
        TextButton(
            onClick = {
                scope.launch { readSecret(key)?.let { clipboard.setText(AnnotatedString(it)) } }
            },
            modifier = Modifier.testTag(Ids.CONNECTED_APPS_ITEM_COPY_SECRET),
        ) {
            Text(stringResource(R.string.settings_mail_copy_secret))
        }
    }
}

/** One `connected-apps-blocked-item`: the client id **verbatim**, as the request
 *  card showed it — nothing here parses it into a host or a name — and when it was
 *  blocked, with Unblock. */
@Composable
private fun BlockedRow(
    blocked: BlockedAppRow,
    onUnblock: (String) -> Unit,
    formatTime: (Long) -> String,
) {
    val since = stringResourceFmt(R.string.connected_apps_blocked_since, formatTime(blocked.blockedAtMillis))
    Card(modifier = Modifier.fillMaxWidth()) {
        Column(
            modifier = Modifier
                .padding(12.dp)
                .fillMaxWidth()
                .testTag(Ids.CONNECTED_APPS_BLOCKED_ITEM)
                .semantics { text = AnnotatedString("${blocked.clientId}\n$since") },
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(blocked.clientId, style = MaterialTheme.typography.bodyMedium)
            Text(since, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            TextButton(
                onClick = { onUnblock(blocked.clientId) },
                modifier = Modifier.testTag(Ids.CONNECTED_APPS_BLOCKED_ITEM_UNBLOCK),
            ) {
                Text(stringResource(R.string.connected_apps_unblock))
            }
        }
    }
}
