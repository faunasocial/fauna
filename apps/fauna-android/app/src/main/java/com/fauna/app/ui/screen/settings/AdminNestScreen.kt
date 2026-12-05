package com.fauna.app.ui.screen.settings

import androidx.compose.foundation.text.selection.SelectionContainer
import com.fauna.app.ui.navigation.exitAdminToPrimary
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.KeyboardOptions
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
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.navigation.NavController
import com.fauna.app.BuildConfig
import com.fauna.app.R
import com.fauna.app.ui.components.DisabledControlReasonText
import com.fauna.app.ui.util.ValueFormat
import com.fauna.app.ui.util.askForm
import com.fauna.app.ui.util.faunaFormGate
import com.fauna.app.ui.util.faunaGate
import com.fauna.app.ui.util.formRefusal
import com.fauna.app.ui.util.and
import com.fauna.app.ui.util.blockedReason
import com.fauna.app.ui.util.faunaReadGate
import com.fauna.app.ui.util.paintedReason
import com.fauna.app.ui.util.pressAsked
import com.fauna.app.ui.util.isPossible
import com.fauna.app.ui.util.isShown
import com.fauna.app.ui.util.localized
import com.fauna.app.ui.util.resolveLocalized
import com.fauna.app.ui.viewmodel.AdminNestVM
import com.fauna.app.ui.viewmodel.AdminEntryRereadEffect
import com.fauna.app.ui.viewmodel.FeatureAuthoringState
import com.fauna.app.ui.viewmodel.FeatureEditorActions
import com.fauna.ffi.FfiAdminRegionView
import com.fauna.ffi.FfiAdminUpdateChannelView
import com.fauna.ffi.FfiAdminWebAppOriginView
import com.fauna.ffi.provisioning.UpdateChannel
import com.fauna.ffi.FfiIssuerForcedArm
import com.fauna.ffi.FfiIssuerKeyRow
import com.fauna.ffi.FfiIssuerKeyView
import com.fauna.ffi.FfiWebAppOrigin
import uniffi.fauna_core.LocalizedText
import uniffi.fauna_core.NodeMode
import uniffi.fauna_core.Possibility
import social.fauna.generated.Ids
import com.fauna.app.ui.controls.AlertDialog
import com.fauna.app.ui.controls.Button
import com.fauna.app.ui.controls.OutlinedButton
import com.fauna.app.ui.controls.OutlinedTextField
import com.fauna.app.ui.controls.TextButton

/**
 * The admin `admin-nest` page (admin.md § N Nest): the home for nest-wide admin
 * settings that aren't a feature page, introduced by the per-page-services
 * redesign (2026-06-04, admin.md § Admin IA redesign — which removed the
 * standalone `admin-services` page). It carries:
 *
 *  - the admin `admin-service-pairing-toggle` / `-status` (the one live
 *    service flag that gates `fauna.pair.add`; the user-facing link/unlink
 *    surface lives on `nests` — moved off the removed Services page),
 *  - the admin-set client-facing API `admin-nest-serving-port-*` field
 *    (`fauna.admin.set_serving_port`; nest/common.md § Serving ports),
 *  - the `admin-nest-nat-mode-*` control (`fauna.setup.nat_mode` via the
 *    shared `AdminNatModeMachine` — the post-onboarding change surface for
 *    the NAT axis the wizard's `nat_mode_choice` page confirms once at claim),
 *  - the read-only host-OS-maintenance row (`nest-os-*`, installers/vps.md
 *    § Host OS Maintenance § 4 — status line + count badge + restart-now),
 *  - the outside-app sign-in key section (`admin-nest-oauth-*`,
 *    authorization-server.md § The issuer → Two rotation arms) directly after
 *    the deployment-identity rotation, and
 *  - the `admin-factory-reset-*` danger zone (moved off Settings).
 *
 * Stateless [AdminNestContent] is split out for the Compose test harness; the
 * VM-bound [AdminNestScreen] is the wrapper the NavHost mounts. Dumb renderer
 * over [AdminNestVM] — no nest logic in the shell (priority #2). Mirrors the
 * Linux lead (`apps/fauna-linux/src/views/admin.rs` `build_nest_page`).
 *
 * The android admin pages are NavHost routes (admin.md § Navigation model lists
 * the cross-app shell-unification as a separate gap); `admin-nav-back` here
 * pops back to the admin dashboard, matching the sibling admin pages.
 */
@Composable
fun AdminNestScreen(
    navController: NavController,
    onFactoryResetComplete: () -> Unit,
    vm: AdminNestVM = hiltViewModel(),
) {
    AdminEntryRereadEffect(vm.entryReread)
    val pairing by vm.pairing.collectAsState()
    val servingPort by vm.servingPort.collectAsState()
    val frontedByRouter by vm.frontedByRouter.collectAsState()
    val osHostStatusPresent by vm.osHostStatusPresent.collectAsState()
    val osSecurityUpdates by vm.osSecurityUpdates.collectAsState()
    val osRebootPending by vm.osRebootPending.collectAsState()
    val restartingNow by vm.restartingNow.collectAsState()
    val working by vm.working.collectAsState()
    val error by vm.error.collectAsState()
    val natSelectedMode by vm.natSelectedMode.collectAsState()
    val natMessage by vm.natMessage.collectAsState()
    val natSubmitEnabled by vm.natSubmitEnabled.collectAsState()
    val natSubmitting by vm.natSubmitting.collectAsState()
    val natSelectAnswer by vm.natSelectAnswer.collectAsState()
    val natSaveAnswer by vm.natSaveAnswer.collectAsState()
    val nestWriteAnswer by vm.nestWriteAnswer.collectAsState()
    val regionView by vm.regionView.collectAsState()
    val regionWorking by vm.regionWorking.collectAsState()
    val webAppOriginView by vm.webAppOriginView.collectAsState()
    val webAppOriginDraft by vm.webAppOriginDraft.collectAsState()
    val webAppOriginWorking by vm.webAppOriginWorking.collectAsState()
    val updateChannelView by vm.updateChannelView.collectAsState()
    val updateChannelDraft by vm.updateChannelDraft.collectAsState()
    val updateChannelWorking by vm.updateChannelWorking.collectAsState()
    val seedRotateConfirm by vm.seedRotateConfirm.collectAsState()
    val seedRotateStatus by vm.seedRotateStatus.collectAsState()
    val takedownArmed by vm.takedownArmed.collectAsState()
    val takedownStatus by vm.takedownStatus.collectAsState()
    val reports by vm.reports.collectAsState()
    val blocked by vm.blocked.collectAsState()
    val takedownPrefill by vm.takedownPrefill.collectAsState()
    // ONE flow for the whole sign-in key section, so a dispatch's verdict,
    // re-read key set and released in-flight guard recompose together.
    val oauth by vm.oauth.collectAsState()
    val featureLimits by vm.featureLimits.state.collectAsState()

    AdminNestContent(
        pairing = pairing,
        servingPort = servingPort,
        frontedByRouter = frontedByRouter,
        osHostStatusPresent = osHostStatusPresent,
        osSecurityUpdates = osSecurityUpdates,
        osRebootPending = osRebootPending,
        restartingNow = restartingNow,
        working = working,
        // A refused cell or a failed editor write lands on the same page-level
        // `error-message` as every other failure here.
        error = error ?: featureLimits.error ?: featureLimits.readError,
        featureLimits = featureLimits,
        featureLimitsActions = vm.featureLimits.actions(),
        natSelectedMode = natSelectedMode,
        natMessage = natMessage,
        natSubmitEnabled = natSubmitEnabled,
        natSubmitting = natSubmitting,
        natSelectAnswer = natSelectAnswer,
        natSaveAnswer = natSaveAnswer,
        nestWriteAnswer = nestWriteAnswer,
        regionView = regionView,
        regionWorking = regionWorking,
        webAppOriginView = webAppOriginView,
        webAppOriginDraft = webAppOriginDraft,
        webAppOriginWorking = webAppOriginWorking,
        onSelectWebAppOrigin = vm::selectWebAppOrigin,
        onSaveWebAppOrigin = vm::saveWebAppOrigin,
        updateChannelView = updateChannelView,
        updateChannelDraft = updateChannelDraft,
        updateChannelWorking = updateChannelWorking,
        onSelectUpdateChannel = vm::selectUpdateChannel,
        onSaveUpdateChannel = vm::saveUpdateChannel,
        seedRotateConfirm = seedRotateConfirm,
        seedRotateStatus = seedRotateStatus,
        takedownArmed = takedownArmed,
        takedownStatus = takedownStatus,
        oauthKeys = oauth.keys,
        oauthArmed = oauth.armed,
        oauthStatus = oauth.status,
        oauthInFlight = oauth.inFlight,
        onBack = { navController.exitAdminToPrimary() },
        onSetPairing = vm::setPairing,
        onSaveServingPort = vm::setServingPort,
        onInvalidServingPort = vm::reportInvalidServingPort,
        onRestartNow = vm::restartNow,
        onSelectNatMode = vm::selectNatMode,
        onSaveNatMode = vm::saveNatMode,
        onSaveRegion = vm::setRegion,
        onWithdrawRegion = { vm.setRegion(null) },
        onInvalidRegion = vm::reportInvalidRegion,
        onArmSeedRotate = vm::armSeedRotate,
        onCancelSeedRotate = vm::cancelSeedRotate,
        onConfirmSeedRotate = vm::confirmSeedRotate,
        onArmTakedown = vm::armTakedown,
        onCancelTakedown = vm::cancelTakedown,
        onConfirmTakedown = vm::confirmTakedown,
        onRotateIssuerKey = vm::rotateIssuerKey,
        onArmOauthForced = vm::armOauthForced,
        onCancelOauthForced = vm::cancelOauthForced,
        onConfirmOauthForced = vm::confirmOauthForced,
        onFactoryReset = { vm.factoryReset(onFactoryResetComplete) },
        onRetire = { navController.navigate("settings/admin-nest-retire") },
        reports = reports,
        takedownPrefill = takedownPrefill,
        onResolveReport = vm::resolveReport,
        onOpenReportTakedown = vm::openReportTakedown,
        onConsumeTakedownPrefill = vm::consumeTakedownPrefill,
        blocked = blocked,
        onBlockReport = vm::armBlock,
        onUnblock = vm::armUnblock,
        onCancelBlock = vm::cancelBlock,
        onConfirmBlock = vm::confirmBlock,
        // The shared rule editor's admin mounting (nest-rules.md § The shared
        // rule editor (a); admin.md § N. Nest → Nest rules).
        rulesSection = { AdminNestRulesSection() },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AdminNestContent(
    pairing: Boolean,
    servingPort: Int,
    frontedByRouter: Boolean,
    osHostStatusPresent: Boolean,
    osSecurityUpdates: Int,
    osRebootPending: Boolean,
    restartingNow: Boolean,
    working: Boolean,
    error: String?,
    natSelectedMode: NodeMode,
    natMessage: LocalizedText?,
    natSubmitEnabled: Boolean,
    natSubmitting: Boolean,
    // Controls wait for their read (admin.md § Errors & edge cases): the NAT
    // radios' and save's answers — the shared `AdminNatModeMachine`
    // `select_possibility` / `save_possibility` over `fauna.setup.status` —
    // and the pairing toggle's and serving-port input's and save's answer —
    // `write_after_read_possibility` over the page's own reflective read.
    // Each painted, and asked again at the press. Defaulted possible so a
    // content test that predates them still composes.
    natSelectAnswer: Possibility = Possibility.Possible,
    natSaveAnswer: Possibility = Possibility.Possible,
    nestWriteAnswer: Possibility = Possibility.Possible,
    regionView: FfiAdminRegionView?,
    regionWorking: Boolean,
    seedRotateConfirm: AdminNestVM.SeedRotateConfirmState?,
    seedRotateStatus: String?,
    takedownArmed: AdminNestVM.TakedownArmed?,
    takedownStatus: String?,
    oauthKeys: AdminNestVM.OauthKeysRead,
    oauthArmed: AdminNestVM.OauthArmed?,
    oauthStatus: String?,
    oauthInFlight: Boolean,
    onBack: () -> Unit,
    onSetPairing: (Boolean) -> Unit,
    onSaveServingPort: (Int) -> Unit,
    // A refused serving-port save's reason (the shared draft answer asked
    // again at the press), for the page's `error-message`.
    onInvalidServingPort: (String) -> Unit,
    onRestartNow: () -> Unit,
    onSelectNatMode: (NodeMode) -> Unit,
    onSaveNatMode: () -> Unit,
    onSaveRegion: (String) -> Unit,
    onWithdrawRegion: () -> Unit,
    // A refused region save's reason, for the page's `error-message`.
    onInvalidRegion: (String) -> Unit,
    onArmSeedRotate: () -> Unit,
    onCancelSeedRotate: () -> Unit,
    onConfirmSeedRotate: () -> Unit,
    onArmTakedown: (String, Boolean, String, Boolean, com.fauna.ffi.FfiTakedownFormView) -> Unit,
    onCancelTakedown: () -> Unit,
    onConfirmTakedown: () -> Unit,
    onRotateIssuerKey: () -> Unit,
    onArmOauthForced: (FfiIssuerForcedArm) -> Unit,
    onCancelOauthForced: () -> Unit,
    onConfirmOauthForced: (FfiIssuerForcedArm) -> Unit,
    onFactoryReset: () -> Unit,
    /** `admin-nest-retire-button`: open the `nest_retire` page over this session. */
    onRetire: () -> Unit = {},
    // The shared `parse_port` validator (u16 in [1, 65535], reject 0), injected so
    // the Robolectric content-test can pass an FFI-free stub (mirrors AttendeeRow's
    // `view`; symmetric with AdminCalendarContent's CaldavPortField).
    parsePort: (String) -> Int? = { com.fauna.ffi.parsePort(it)?.toInt() },
    // The shared `admin_parse_region_code` validator (declared, never
    // detected — no case-fold), injected for the same FFI-free-test reason.
    parseRegionCode: (String) -> String? = {
        runCatching { com.fauna.ffi.adminParseRegionCode(it) }.getOrNull()
    },
    // The two saves' draft answers (admin.md § Errors & edge cases, the form
    // bullet): `fauna_client_admin::{serving_port_possibility,
    // region_possibility}`. Each save is painted from its answer and asks it
    // again at the press; fail open off the native path ([askForm]).
    // The serving port's two answers (`fauna_client_admin::
    // {serving_port_settable_possibility, serving_port_save_possibility}`):
    // blocked with the fronted hint behind the cloud router, the save then
    // folding the port draft. The page adds no fronted check of its own.
    servingPortSettable: (frontedByRouter: Boolean) -> Possibility =
        { askForm { com.fauna.ffi.adminServingPortSettablePossibility(it) } },
    servingPortDraft: (frontedByRouter: Boolean, raw: String) -> Possibility =
        { fronted, raw -> askForm { com.fauna.ffi.adminServingPortSavePossibility(fronted, raw) } },
    regionDraft: (String) -> Possibility = { askForm { com.fauna.ffi.adminRegionPossibility(it) } },
    // The admin host of the shared feature-policy editor
    // (`admin-nest-feature-limits-*`) — defaulted like the sections below, so a
    // content-test that predates it still composes (the section then reads as
    // "not loaded yet" and is absent).
    featureLimits: FeatureAuthoringState = FeatureAuthoringState(),
    featureLimitsActions: FeatureEditorActions = FeatureEditorActions.None,
    // Web-app origin section (`admin-nest-web-app-origin-*`) — defaulted so a
    // content-test that predates the section still composes; the section then
    // reads as "not loaded yet" (radios disabled, nothing marked).
    webAppOriginView: FfiAdminWebAppOriginView? = null,
    webAppOriginDraft: FfiWebAppOrigin? = null,
    webAppOriginWorking: Boolean = false,
    onSelectWebAppOrigin: (FfiWebAppOrigin) -> Unit = {},
    onSaveWebAppOrigin: () -> Unit = {},
    updateChannelView: FfiAdminUpdateChannelView? = null,
    updateChannelDraft: UpdateChannel? = null,
    updateChannelWorking: Boolean = false,
    onSelectUpdateChannel: (UpdateChannel) -> Unit = {},
    onSaveUpdateChannel: () -> Unit = {},
    setAnswers: AdminNestSetAnswers = AdminNestSetAnswers(),
    // The shared `takedown_form_view` fold (moderation.md § Legal takedown →
    // Invocation surface), injected for the same FFI-free-test reason.
    takedownFormView: (String, Boolean, String, Boolean) -> com.fauna.ffi.FfiTakedownFormView =
        { id, conversation, reference, restore ->
            com.fauna.ffi.takedownFormView(id, conversation, reference, restore)
        },
    // The shared `issuer_key_row_label` / `issuer_key_rotate_cost` folds
    // (authorization-server.md § The issuer), injected for the same FFI-free-
    // test reason. The row label's second argument is the wall clock at paint,
    // in epoch seconds — a retired key's countdown is the point of its line.
    issuerKeyRowLabel: (FfiIssuerKeyRow, Long) -> LocalizedText =
        { row, nowSecs -> com.fauna.ffi.issuerKeyRowLabel(row, nowSecs) },
    issuerKeyRotateCost: (FfiIssuerKeyView) -> LocalizedText =
        { view -> com.fauna.ffi.issuerKeyRotateCost(view) },
    // The open abuse reports (`admin-nest-reports-section`; moderation.md §
    // User-initiated reporting → *Where it lands*) and the takedown console's
    // one-shot prefill from a row's *open takedown*. Defaults keep the existing
    // Robolectric harnesses unchanged.
    reports: AdminNestVM.ReportsState = AdminNestVM.ReportsState(),
    takedownPrefill: com.fauna.ffi.FfiTakedownPrefill? = null,
    onResolveReport: (com.fauna.ffi.FfiReportQueueRow, Boolean) -> Unit = { _, _ -> },
    onOpenReportTakedown: (com.fauna.ffi.FfiReportQueueRow) -> Unit = {},
    onConsumeTakedownPrefill: () -> Unit = {},
    // The admin block of a reported item (moderation.md § Admin block of a
    // reported item): the Block verb on a queue row, the blocked list below it,
    // and the one armed confirm both lists share.
    blocked: AdminNestVM.BlockedState = AdminNestVM.BlockedState(),
    onBlockReport: (com.fauna.ffi.FfiReportQueueRow) -> Unit = {},
    onUnblock: (com.fauna.ffi.FfiBlockedRow) -> Unit = {},
    onCancelBlock: () -> Unit = {},
    onConfirmBlock: () -> Unit = {},
    // `admin-nest-rules-section` — a slot, so a host test renders the page
    // without the editor's Hilt host.
    rulesSection: @Composable () -> Unit = {},
) {
    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Text(
                        stringResource(R.string.admin_nest_page_title),
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_HEADING),
                    )
                },
                navigationIcon = {
                    IconButton(
                        onClick = onBack,
                        modifier = Modifier.testTag(Ids.ADMIN_NAV_BACK),
                    ) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.common_back))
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
                stringResource(R.string.admin_nest_page_description),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            // ── Admin pairing toggle (fauna.admin.services.update name="pairing") ──
            // The nest-level master switch for user-initiated nest pairing
            // (per-user multi-homing). Default on; off → the nest rejects
            // fauna.pair.add. Moved off the removed Services page.
            PairingRow(
                checked = pairing,
                working = working,
                onCheckedChange = onSetPairing,
                answer = nestWriteAnswer,
                onRefused = onInvalidServingPort,
            )

            // ── Serving port (fauna.admin.set_serving_port) ──
            // The admin-set client-facing API serving port (nest/common.md §
            // Serving ports), the symmetric twin of the CalDAV port on
            // admin-calendar. A text_input + save button (no shared policy
            // machine): seeded from setup.status, written via the raw
            // fauna.admin.set_serving_port kind. Governs only the router-less
            // direct listener; inert behind the :443 SNI router.
            ServingPortField(
                servingPort = servingPort,
                frontedByRouter = frontedByRouter,
                working = working,
                onSavePort = onSaveServingPort,
                onInvalidPort = onInvalidServingPort,
                parsePort = parsePort,
                settable = servingPortSettable,
                portDraft = servingPortDraft,
                readAnswer = nestWriteAnswer,
            )

            // ── NAT-mode control (fauna.setup.nat_mode via the shared AdminNatModeMachine) ──
            // The post-onboarding change surface for the axis the wizard's
            // nat_mode_choice page confirmed once at claim (admin.md § Nest →
            // NAT-mode control). Radios + save + status off the shared machine;
            // radio labels reuse the onboarding.nat_mode strings so both surfaces
            // read identically. No defer button — navigating away is the defer.
            // Save stays enabled after success (mutable upsert; an immediate
            // re-flip is allowed).
            NatModeSection(
                selectedMode = natSelectedMode,
                message = natMessage,
                submitEnabled = natSubmitEnabled,
                submitting = natSubmitting,
                onSelect = onSelectNatMode,
                onSave = onSaveNatMode,
                selectAnswer = natSelectAnswer,
                saveAnswer = natSaveAnswer,
                onRefused = onInvalidServingPort,
            )

            // ── Web-app origin (fauna.admin.web_app_origin.{get,set}) ──
            // What this nest's own address answers: the app it ships, or a
            // redirect to the central origin (admin.md § N Nest → Web-app
            // origin), directly after NAT mode and mirroring its radio shape.
            // Every sentence, the can-set verdict and whether the section and
            // its central radio exist are the shared FfiAdminWebAppOriginView
            // fold (tui's admin/nest.rs, the reference leg) — this file paints
            // and wires, decides nothing.
            WebAppOriginSection(
                view = webAppOriginView,
                draft = webAppOriginDraft,
                working = webAppOriginWorking,
                onSelect = onSelectWebAppOrigin,
                onSave = onSaveWebAppOrigin,
                setAnswers = setAnswers,
            )

            // ── Update channel (fauna.admin.update_channel.{get,set}) ──
            // Which builds this nest installs on its own (nest/update-channel.md
            // § The UI; admin.md § N Nest → Update channel), directly after the
            // web-app origin and mirroring its radio shape. The radios' labels
            // and descriptions, every status sentence and the can-set verdict
            // are the shared FfiAdminUpdateChannelView fold (tui's
            // admin/nest.rs, the reference leg) — this file paints and wires.
            UpdateChannelSection(
                view = updateChannelView,
                draft = updateChannelDraft,
                working = updateChannelWorking,
                onSelect = onSelectUpdateChannel,
                onSave = onSaveUpdateChannel,
                setAnswers = setAnswers,
            )

            // ── Declared region (fauna.admin.region.{get,set}) ──
            // The deployment's legal situs — the region tier's one human
            // choice (region-blocking.md § Region determination;
            // dynamic-features.md § The region tier). Every rendering
            // decision is the shared FfiAdminRegionView fold (tui's
            // admin/nest.rs, the reference leg) — this file paints exactly
            // what it hands back and wires two buttons; it decides nothing
            // about the plane. DECLARED, NEVER DETECTED (ratified
            // 2026-08-11): no detect/prefill affordance here.
            RegionSection(
                view = regionView,
                working = regionWorking,
                onSave = onSaveRegion,
                onWithdraw = onWithdrawRegion,
                onInvalidRegion = onInvalidRegion,
                parseRegionCode = parseRegionCode,
                regionDraft = regionDraft,
            )

            // ── Feature limits for everyone (fauna.features.policy.{get,update}) ──
            // The admin's nest-wide authored documents, directly after Declared
            // region (admin.md § N Nest → Feature limits). One row per gated
            // feature the nest carries, and an Edit button that opens the shared
            // editor right under the row; every sentence and the whole editor are
            // the shared `FfiPolicyEditor`'s — this paints and wires.
            FeatureLimitsAdminSection(featureLimits, featureLimitsActions)

            // ── Host-OS maintenance (nest-os-*, installers/vps.md § Host OS Maintenance § 4) ──
            // Read-only patch/reboot status for the host Ubuntu box of an
            // onboarded VPS, off the os_* fields on setup.status. The status line
            // is always present (shared os_maintenance_status_label, single-sourced
            // across all 7 apps); the count badge shows only when updates pend;
            // the restart-now button shows only when a reboot pends and drives
            // fauna.admin.request_host_restart. A nest with no host channel reads
            // no host-status file → "OS status not reported by this host".
            OsMaintenanceRow(
                hostStatusPresent = osHostStatusPresent,
                securityUpdates = osSecurityUpdates,
                rebootPending = osRebootPending,
                restartingNow = restartingNow,
                onRestartNow = onRestartNow,
            )

            // ── Deployment-identity rotation (admin-nest-seed-rotate-*) ──
            // Give this nest a brand-new deployment identity — evicts every
            // previously-trusted holder's authority; the roster of admins who
            // inherit the new identity IS the confirm surface. Inline
            // expanding section (not a modal, unlike Factory reset below):
            // the roster is dynamic, indexed content that must keep
            // re-rendering while armed. Mirrors linux `views/admin.rs`'s
            // three-state shape exactly (`AdminNestVM.SeedRotateConfirmState`).
            SeedRotateSection(
                confirm = seedRotateConfirm,
                status = seedRotateStatus,
                onArm = onArmSeedRotate,
                onCancel = onCancelSeedRotate,
                onConfirm = onConfirmSeedRotate,
            )

            // ── Outside-app sign-in keys (admin-nest-oauth-*) ──
            // The nest-held OAuth issuer key set and its refresh-token secret
            // (authorization-server.md § The issuer → Two rotation arms):
            // directly after the deployment identity, the same class of
            // deployment crypto (admin.md § N Nest). No nav entry. Every
            // sentence is a shared fauna_client_admin fold; this paints and
            // wires. Mirrors tui's `admin/nest.rs::oauth_elements`.
            OauthKeysSection(
                keys = oauthKeys,
                armed = oauthArmed,
                status = oauthStatus,
                inFlight = oauthInFlight,
                issuerKeyRowLabel = issuerKeyRowLabel,
                issuerKeyRotateCost = issuerKeyRotateCost,
                onRotate = onRotateIssuerKey,
                onArm = onArmOauthForced,
                onCancel = onCancelOauthForced,
                onConfirm = onConfirmOauthForced,
            )

            HorizontalDivider()

            // ── Legal takedown (admin-nest-takedown-*) ──
            // The legal-compulsion console (moderation.md § Legal takedown →
            // Invocation surface, ruled 2026-08-16). The
            // draft fields are local (no other part of this page observes
            // them); the arm control's fold is pure, so it recomputes on
            // every recomposition with no async intermediate — simpler than
            // deployment-identity rotation above. Mirrors linux
            // `views/admin.rs`'s `build_nest_page` (the reference leg).
            TakedownSection(
                armed = takedownArmed,
                status = takedownStatus,
                takedownFormView = takedownFormView,
                onArm = onArmTakedown,
                onCancel = onCancelTakedown,
                onConfirm = onConfirmTakedown,
                prefill = takedownPrefill,
                onPrefillConsumed = onConsumeTakedownPrefill,
            )

            HorizontalDivider()

            // ── Reports queue (admin-nest-reports-*; moderation.md § User-initiated
            // reporting → *Where it lands*) — directly after the takedown console it
            // pre-fills, as ui.yaml's admin-nest element order declares.
            ReportsQueueSection(
                reports = reports,
                onResolve = onResolveReport,
                onOpenTakedown = onOpenReportTakedown,
                onBlock = onBlockReport,
            )

            // ── Blocked items (admin-nest-blocked-*) — below the queue: a blocked
            // item's report has left the open queue, so Unblock acts from here.
            BlockedItemsSection(
                blocked = blocked,
                onUnblock = onUnblock,
                onCancel = onCancelBlock,
                onConfirm = onConfirmBlock,
            )

            // ── Nest rules (admin-nest-rules-section) — the shared rule editor
            // after the reports queue and its blocked list, as ui.yaml's
            // admin-nest element order declares (admin.md § N. Nest).
            rulesSection()

            HorizontalDivider()

            // ── Retire this server (nest-retirement.md § Layout & flow) — between
            // the reports section and Factory reset, labelled sharply apart from
            // it: reset wipes a box you keep, retire destroys it.
            if (!BuildConfig.KIDS) {
                RetireSection(onRetire)

                HorizontalDivider()
            }

            // ── Danger zone — Factory reset ──
            FactoryResetSection(onFactoryReset)

            // Per-page error surface (rule #2): a failed services.{list,update}
            // on the pairing path or a failed factory_reset routes here.
            //
            // No `else` placeholder — ui.yaml conformance is about the id EXISTING
            // on the page, not about it being permanently on screen. A shim
            // carrying this id must leave the tree when it has nothing to say
            // (`e2e-conventions.md` convention 2's rider, obligation (a)); the
            // bridge resolves visibility as bare existence in the semantics tree
            // (`ElementOps.isVisible` = `findAll(id).isNotEmpty()`), so the empty
            // `Box` this used to render made `is_visible("error-message")`
            // structurally true on a clean page.
            if (!error.isNullOrEmpty()) {
                SelectionContainer {
                    Text(
                        error,
                        color = MaterialTheme.colorScheme.error,
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.testTag(Ids.ERROR_MESSAGE),
                    )
                }
            }
        }
    }
}

/** The admin pairing row: title + description on the left, a status badge +
 *  reflective toggle on the right. The status text is the canonical
 *  Enabled/Disabled label (reused from the services_page namespace). */
@Composable
private fun PairingRow(
    checked: Boolean,
    working: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    answer: Possibility,
    onRefused: (String) -> Unit,
) {
    val context = LocalContext.current
    // A dispatch-on-change toggle IS the commit, so it declares (the offline
    // gate's "the commit gates, not the buffer" rule — there is no Save beside
    // it to carry the declaration instead). It waits for the reflective read
    // first: never flipped from the `false` the page starts at.
    val gate = faunaReadGate(
        answer,
        faunaGate("fauna.admin.services.update", enabled = !working && answer.isPossible),
    )
    Card(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    stringResource(R.string.admin_services_page_pairing),
                    style = MaterialTheme.typography.titleMedium,
                )
                Text(
                    stringResource(R.string.admin_services_page_pairing_desc),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Text(
                stringResource(
                    if (checked) R.string.admin_services_page_enabled
                    else R.string.admin_services_page_disabled
                ),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.testTag(Ids.ADMIN_SERVICE_PAIRING_STATUS),
            )
            Switch(
                checked = checked,
                onCheckedChange = { on -> pressAsked(context, answer, onRefused) { onCheckedChange(on) } },
                enabled = gate.enabled,
                modifier = Modifier.testTag(Ids.ADMIN_SERVICE_PAIRING_TOGGLE).paintedReason(gate.reason),
            )
        }
        DisabledControlReasonText(
            gate.reason,
            modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 12.dp),
        )
    }
}

/** The admin-set client-facing API serving-port field: a numeric text_input +
 *  save button (mirrors AdminCalendarScreen's `CaldavPortField`). The save is
 *  painted from the shared `serving_port_possibility` ([portDraft], a port in
 *  [1, 65535]) and asks it again at the press — blocked → `onInvalidPort` with
 *  its reason (the VM surfaces it on `error-message`, no dispatch), else
 *  `onSavePort` drives `fauna.admin.set_serving_port`. The entry seeds from the persisted
 *  port (`remember(servingPort)`), so a re-read after save re-seeds it. */
@Composable
private fun ServingPortField(
    servingPort: Int,
    frontedByRouter: Boolean,
    working: Boolean,
    onSavePort: (Int) -> Unit,
    onInvalidPort: (String) -> Unit,
    parsePort: (String) -> Int?,
    settable: (frontedByRouter: Boolean) -> Possibility,
    portDraft: (frontedByRouter: Boolean, raw: String) -> Possibility,
    readAnswer: Possibility,
) {
    val context = LocalContext.current
    var edited by remember(servingPort) { mutableStateOf(servingPort.toString()) }
    // The port shown is the reflective read's: typing over (or saving) an
    // unread value would send a guess. A router-fronted nest keeps its
    // read-only render with its hint.
    // The input's answer: the read first, then the shared settable answer
    // (blocked with the fronted hint behind the cloud router).
    val inputAnswer = readAnswer and settable(frontedByRouter)
    val inputReason = localized(inputAnswer.blockedReason)

    Card(modifier = Modifier.fillMaxWidth()) {
        Column(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            OutlinedTextField(
                value = edited,
                onValueChange = { edited = it.filter(Char::isDigit) },
                label = { Text(stringResource(R.string.admin_nest_page_serving_port_label)) },
                supportingText = { Text(stringResource(R.string.admin_nest_page_serving_port_desc)) },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                // Read-only behind the cloud :443 SNI router — the chosen port is
                // inert and the nest rejects a write. nest/common.md § Serving ports.
                enabled = !working && inputAnswer.isPossible,
                modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_SERVING_PORT_INPUT)
                    .paintedReason(inputReason),
            )
            // The commit gates; the input above it stays live so the admin can
            // still type. The page's own predicate is handed over rather than
            // re-tested beside the verdict.
            // The draft answer folds after the page's own predicate: behind
            // the router or mid-write the save is simply not offered live.
            // The read folds first, so a page still loading says so before
            // any draft complaint.
            val draft = portDraft(frontedByRouter, edited)
            val gate = faunaReadGate(
                readAnswer,
                faunaGate(
                    "fauna.admin.set_serving_port",
                    enabled = !working && (readAnswer and draft).isPossible,
                ),
                draft,
            ).let { if (working && readAnswer.isPossible) it.copy(enabled = false, reason = null) else it }
            Button(
                onClick = {
                    val refusal = formRefusal(context, readAnswer and portDraft(frontedByRouter, edited))
                    val port = parsePort(edited)
                    when {
                        refusal != null -> refusal.reason?.let(onInvalidPort)
                        port != null -> onSavePort(port)
                    }
                },
                enabled = gate.enabled,
                modifier = Modifier.testTag(Ids.ADMIN_NEST_SERVING_PORT_SAVE_BUTTON).paintedReason(gate.reason),
            ) { Text(stringResource(R.string.admin_nest_page_serving_port_save)) }
            DisabledControlReasonText(gate.reason)
        }
    }
}

/** The admin-nest NAT-mode control (admin.md § Nest → NAT-mode control): two
 *  radios + a status line + save button, driven by the shared
 *  `AdminNatModeMachine` snapshot. Radio rows use the selectable-row idiom
 *  (mirrors `PrivacySettingsScreen`'s inbox-mode radios) so the whole label —
 *  not just the small radio circle — is the click target. No defer button —
 *  navigating away is the defer (a post-onboarding flip does NOT re-derive
 *  the § 3b claim-time serving enables). */
@Composable
private fun NatModeSection(
    selectedMode: NodeMode,
    message: LocalizedText?,
    submitEnabled: Boolean,
    submitting: Boolean,
    onSelect: (NodeMode) -> Unit,
    onSave: () -> Unit,
    selectAnswer: Possibility,
    saveAnswer: Possibility,
    onRefused: (String) -> Unit,
) {
    val context = LocalContext.current
    // Save commits; the two radios above it are the buffer and stay live while
    // offline, so an admin can still choose a mode and commit on reconnect —
    // but both wait for the read (a failed one leaves them blocked: the
    // pre-selected `public` is not a mode the page read).
    val gate = faunaReadGate(
        saveAnswer,
        faunaGate("fauna.setup.nat_mode", enabled = submitEnabled && saveAnswer.isPossible),
    )
    val radiosLive = !submitting && selectAnswer.isPossible
    val radioReason = localized(selectAnswer.blockedReason)
    Card(modifier = Modifier.fillMaxWidth()) {
        Column(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(
                stringResource(R.string.admin_nest_page_nat_mode_label),
                style = MaterialTheme.typography.titleMedium,
            )
            NatModeRadioRow(
                testTag = Ids.ADMIN_NEST_NAT_MODE_PUBLIC_RADIO,
                selected = selectedMode == NodeMode.PUBLIC,
                enabled = radiosLive,
                reason = radioReason,
                onClick = { pressAsked(context, selectAnswer, onRefused) { onSelect(NodeMode.PUBLIC) } },
                label = stringResource(R.string.onboarding_nat_mode_public_label),
                desc = stringResource(R.string.onboarding_nat_mode_public_desc),
            )
            NatModeRadioRow(
                testTag = Ids.ADMIN_NEST_NAT_MODE_PRIVATE_RADIO,
                selected = selectedMode == NodeMode.PRIVATE,
                enabled = radiosLive,
                reason = radioReason,
                onClick = { pressAsked(context, selectAnswer, onRefused) { onSelect(NodeMode.PRIVATE) } },
                label = stringResource(R.string.onboarding_nat_mode_private_label),
                desc = stringResource(R.string.onboarding_nat_mode_private_desc),
            )
            Row(
                modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                SelectionContainer(Modifier.weight(1f)) {
                    Text(
                        localized(message).orEmpty(),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_NAT_MODE_STATUS),
                    )
                }
                Button(
                    onClick = { pressAsked(context, saveAnswer, onRefused) { onSave() } },
                    enabled = gate.enabled,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_NAT_MODE_SAVE_BUTTON).paintedReason(gate.reason),
                ) { Text(stringResource(R.string.admin_nest_page_nat_mode_save)) }
            }
            DisabledControlReasonText(gate.reason)
        }
    }
}

@Composable
private fun NatModeRadioRow(
    testTag: String,
    selected: Boolean,
    enabled: Boolean,
    // A blocked radio's reason, published as its automation `reason`.
    reason: String?,
    onClick: () -> Unit,
    label: String,
    desc: String,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .selectable(
                selected = selected,
                enabled = enabled,
                role = Role.RadioButton,
                onClick = onClick,
            )
            .testTag(testTag)
            .paintedReason(reason)
            .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        RadioButton(selected = selected, onClick = null, enabled = enabled)
        Column(Modifier.weight(1f)) {
            Text(label, style = MaterialTheme.typography.bodyLarge)
            Text(desc, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** The web-app origin section (`admin-nest-web-app-origin-*`,
 *  `fauna.admin.web_app_origin.{get,set}`; admin.md § N Nest → Web-app origin).
 *  Composed only where the view's `sectionPossibility` is shown, the central
 *  radio only where its `centralPossibility` is (`web-content-hosting.md`
 *  § While the central origin is not live, the choice is not offered, rule 5):
 *  nothing until the read lands ([view] `null`) — whether the section exists
 *  is the read's answer. A radio pick is local; the save commits it. */
@Composable
private fun WebAppOriginSection(
    view: FfiAdminWebAppOriginView?,
    draft: FfiWebAppOrigin?,
    working: Boolean,
    onSelect: (FfiWebAppOrigin) -> Unit,
    onSave: () -> Unit,
    setAnswers: AdminNestSetAnswers,
) {
    if (view == null || !view.sectionPossibility.isShown) return
    // The radios and save are painted from the shared `set_possibility`
    // answer (admin.md § Errors & edge cases, *Role and state gates answer one
    // `Possibility` too*): blocked still-loading until the read lands, blocked
    // by the status sentence where the origin cannot be set, and asked with
    // the mode the press would take — a radio's own, the save's draft — so a
    // central draft is refused while the central origin is not live
    // (web-content-hosting.md § While the central origin is not live, rule 5).
    val canSelect = { mode: FfiWebAppOrigin -> setAnswers.webAppOrigin(view, mode).isPossible && !working }
    val canSet = setAnswers.webAppOrigin(view, draft).isPossible && !working
    // The commit gates; the radios above it stay the buffer.
    val gate = faunaGate("fauna.admin.web_app_origin.set", enabled = canSet && draft != null)
    Card(modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_WEB_APP_ORIGIN_SECTION)) {
        Column(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(
                stringResource(R.string.admin_nest_page_web_app_origin_label),
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                stringResource(R.string.admin_nest_page_web_app_origin_desc),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            WebAppOriginRadioRow(
                testTag = Ids.ADMIN_NEST_WEB_APP_ORIGIN_BUNDLED_RADIO,
                selected = draft == FfiWebAppOrigin.BUNDLED,
                enabled = canSelect(FfiWebAppOrigin.BUNDLED),
                onClick = { onSelect(FfiWebAppOrigin.BUNDLED) },
                label = stringResource(R.string.admin_nest_page_web_app_origin_bundled),
            )
            if (view.centralPossibility.isShown) {
                WebAppOriginRadioRow(
                    testTag = Ids.ADMIN_NEST_WEB_APP_ORIGIN_CENTRAL_RADIO,
                    selected = draft == FfiWebAppOrigin.CENTRAL,
                    enabled = canSelect(FfiWebAppOrigin.CENTRAL),
                    onClick = { onSelect(FfiWebAppOrigin.CENTRAL) },
                    label = localized(view.centralLabel).orEmpty(),
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                SelectionContainer(Modifier.weight(1f)) {
                    Text(
                        localized(view.status).orEmpty(),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_WEB_APP_ORIGIN_STATUS),
                    )
                }
                Button(
                    // The press asks the answer the save was painted from again.
                    onClick = { if (setAnswers.webAppOrigin(view, draft).isPossible) onSave() },
                    enabled = gate.enabled,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_WEB_APP_ORIGIN_SAVE_BUTTON),
                ) { Text(stringResource(R.string.admin_nest_page_web_app_origin_save)) }
            }
            DisabledControlReasonText(gate.reason)
            Text(
                localized(view.scope).orEmpty(),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** The update-channel section (`admin-nest-update-channel-*`,
 *  `fauna.admin.update_channel.{get,set}`; nest/update-channel.md § The UI).
 *  Radios stay unmarked and disabled until the read lands ([view] `null`) and
 *  whenever `canSet` is false. A radio pick is local; the save commits it. */
@Composable
private fun UpdateChannelSection(
    view: FfiAdminUpdateChannelView?,
    draft: UpdateChannel?,
    working: Boolean,
    onSelect: (UpdateChannel) -> Unit,
    onSave: () -> Unit,
    setAnswers: AdminNestSetAnswers,
) {
    // Painted from the shared `update_channel_set_possibility` answer, as the
    // origin section above is.
    val answer = setAnswers.updateChannel(view)
    val canSet = answer.isPossible && !working
    val gate = faunaGate("fauna.admin.update_channel.set", enabled = canSet && draft != null)
    Card(modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_UPDATE_CHANNEL_SECTION)) {
        Column(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(
                stringResource(R.string.admin_nest_page_update_channel_label),
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                stringResource(R.string.admin_nest_page_update_channel_desc),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            view?.options?.forEach { option ->
                WebAppOriginRadioRow(
                    testTag = when (option.channel) {
                        UpdateChannel.STABLE -> Ids.ADMIN_NEST_UPDATE_CHANNEL_STABLE_RADIO
                        UpdateChannel.TEST -> Ids.ADMIN_NEST_UPDATE_CHANNEL_TEST_RADIO
                        UpdateChannel.DEV -> Ids.ADMIN_NEST_UPDATE_CHANNEL_DEV_RADIO
                    },
                    selected = draft == option.channel,
                    enabled = canSet,
                    onClick = { onSelect(option.channel) },
                    label = localized(option.label).orEmpty(),
                )
                Text(
                    localized(option.description).orEmpty(),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(start = 40.dp),
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                SelectionContainer(Modifier.weight(1f)) {
                    Text(
                        view?.let { localized(it.status) }
                            ?: stringResource(R.string.admin_nest_page_update_channel_loading),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_UPDATE_CHANNEL_STATUS),
                    )
                }
                Button(
                    // The press asks the answer the save was painted from again.
                    onClick = { if (setAnswers.updateChannel(view).isPossible) onSave() },
                    enabled = gate.enabled,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_UPDATE_CHANNEL_SAVE_BUTTON),
                ) { Text(stringResource(R.string.admin_nest_page_update_channel_save)) }
            }
            DisabledControlReasonText(gate.reason)
        }
    }
}

@Composable
private fun WebAppOriginRadioRow(
    testTag: String,
    selected: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
    label: String,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .selectable(
                selected = selected,
                enabled = enabled,
                role = Role.RadioButton,
                onClick = onClick,
            )
            .testTag(testTag)
            .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        RadioButton(selected = selected, onClick = null, enabled = enabled)
        Text(label, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
    }
}

/** The declared-region section (`admin-nest-region-*`,
 *  `fauna.admin.region.{get,set}`) — the deployment's legal situs, the region
 *  tier's one human choice (region-blocking.md § Region determination;
 *  dynamic-features.md § The region tier). Every rendering decision is the
 *  shared `FfiAdminRegionView` fold (tui `admin/nest.rs`, the reference leg)
 *  — this file paints exactly what it hands back and wires two buttons; it
 *  decides nothing about the plane. Mirrors linux `views/admin.rs`'s
 *  `build_nest_page` region block. [view] is `null` before the first read
 *  resolves — the fresh-install defaults (`REGION_NONE`, no authority/
 *  staleness/withdraw) render meanwhile, matching linux's synchronous
 *  pre-read seed.
 *
 *  ⚠ DECLARED, NEVER DETECTED (ratified 2026-08-11): no detect/prefill
 *  affordance may be added here — [parseRegionCode] deliberately does not
 *  even case-fold (two spellings of one region would both be storable). */
@Composable
private fun RegionSection(
    view: FfiAdminRegionView?,
    working: Boolean,
    onSave: (String) -> Unit,
    onWithdraw: () -> Unit,
    onInvalidRegion: (String) -> Unit,
    // Injected by the caller so the Robolectric content-test can pass an
    // FFI-free stub — mirrors AdminNestContent's `parsePort` param.
    parseRegionCode: (String) -> String?,
    // The save's draft answer, the shared `region_possibility`.
    regionDraft: (String) -> Possibility,
) {
    val context = LocalContext.current
    var edited by remember(view?.declared) { mutableStateOf(view?.declared.orEmpty()) }

    Card(modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_REGION_SECTION)) {
        Column(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                stringResource(R.string.admin_nest_page_region_label),
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                stringResource(R.string.admin_nest_page_region_desc),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            // `admin-nest-region-status` — the declared region, or that none
            // is declared. A NORMAL state, never an error: a deployment that
            // has never declared is conforming.
            SelectionContainer {
                Text(
                    view?.let { localized(it.status) }
                        ?: stringResource(R.string.admin_nest_page_region_none),
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_REGION_STATUS),
                )
            }
            // `admin-nest-region-authority` — present only while a region is
            // declared: before that there is no authority channel to
            // describe, and inventing a line about one would be a claim.
            val authority = view?.authority?.let { localized(it) }
            if (authority != null) {
                Text(
                    authority,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_REGION_AUTHORITY),
                )
            }
            // `admin-nest-region-staleness` — the nest-reported "act when you
            // can" warning, only when the channel is unreached. The rules
            // already received stay in force, so this is a caveat, never an
            // outage.
            val staleness = view?.staleness?.let { localized(it) }
            if (staleness != null) {
                Text(
                    staleness,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_REGION_STALENESS),
                )
            }
            OutlinedTextField(
                value = edited,
                onValueChange = { edited = it },
                label = { Text(stringResource(R.string.admin_nest_page_region_placeholder)) },
                singleLine = true,
                enabled = !working,
                modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_REGION_INPUT),
            )
            // The commit gates; the input above it stays live so the admin
            // can still type. Both save and withdraw drive the same wire
            // kind (`fauna.admin.region.set` with the region present/absent).
            // The save is also painted from the draft answer; the withdraw
            // sends no draft, so it keeps the bare gate.
            val gate = faunaGate("fauna.admin.region.set", enabled = !working)
            val draft = regionDraft(edited)
            val saveGate = faunaFormGate(
                draft,
                faunaGate("fauna.admin.region.set", enabled = !working && draft.isPossible),
            ).let { if (working) it.copy(enabled = false, reason = null) else it }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Button(
                    onClick = {
                        val refusal = formRefusal(context, regionDraft(edited))
                        val code = parseRegionCode(edited)
                        when {
                            refusal != null -> refusal.reason?.let(onInvalidRegion)
                            code != null -> onSave(code)
                        }
                    },
                    enabled = saveGate.enabled,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_REGION_SAVE_BUTTON),
                ) { Text(stringResource(R.string.admin_nest_page_region_save)) }
                // `admin-nest-region-withdraw-button` — shown only while a
                // region is declared. Withdrawing also retires the previous
                // region's feature-policy document nest-side.
                if (view?.canWithdraw == true) {
                    OutlinedButton(
                        onClick = onWithdraw,
                        enabled = gate.enabled,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_REGION_WITHDRAW_BUTTON),
                    ) { Text(stringResource(R.string.admin_nest_page_region_withdraw)) }
                }
            }
            DisabledControlReasonText(saveGate.reason ?: gate.reason)
        }
    }
}

/** Host-OS maintenance row: the always-present localized status line
 *  (`nest-os-maintenance-status`, the shared `os_maintenance_status_label` decision
 *  resolved through android i18n — NOT hand-rolled, following the shared
 *  label-lift precedent), the raw pending-updates count badge (`nest-os-updates-count`, only
 *  when `securityUpdates > 0`, a focused integer split off the categorical line),
 *  and the "restart now" button (`nest-os-restart-now-button`, only when a reboot
 *  pends → `fauna.admin.request_host_restart`). Mirrors the web `+page.svelte`
 *  os-maintenance section + the linux `build_nest_page` os row. */
@Composable
private fun OsMaintenanceRow(
    hostStatusPresent: Boolean,
    securityUpdates: Int,
    rebootPending: Boolean,
    restartingNow: Boolean,
    onRestartNow: () -> Unit,
) {
    Card(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    localized(
                        com.fauna.ffi.osMaintenanceStatusLabel(
                            hostStatusPresent,
                            securityUpdates.toUInt(),
                            rebootPending,
                        )
                    ).orEmpty(),
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.testTag(Ids.NEST_OS_MAINTENANCE_STATUS),
                )
                if (securityUpdates > 0) {
                    Text(
                        securityUpdates.toString(),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.testTag(Ids.NEST_OS_UPDATES_COUNT),
                    )
                }
            }
            if (rebootPending) {
                val gate = faunaGate(
                    "fauna.admin.request_host_restart",
                    enabled = !restartingNow,
                )
                Column {
                    Button(
                        onClick = onRestartNow,
                        enabled = gate.enabled,
                        modifier = Modifier.testTag(Ids.NEST_OS_RESTART_NOW_BUTTON),
                    ) { Text(stringResource(R.string.admin_nest_page_os_restart_now)) }
                    DisabledControlReasonText(gate.reason)
                }
            }
        }
    }
}

// ── Deployment-identity rotation (admin-nest-seed-rotate-*) ───────────
// Inline expanding section, not a modal (unlike Factory reset below): the
// roster is dynamic, indexed content that must keep re-rendering while armed
// — a transient AlertDialog can't hold that. Mirrors linux `views/admin.rs`'s
// three-state shape (`AdminNestVM.SeedRotateConfirmState`: Loading / Failed /
// Ready) exactly.

@Composable
private fun SeedRotateSection(
    confirm: AdminNestVM.SeedRotateConfirmState?,
    status: String?,
    onArm: () -> Unit,
    onCancel: () -> Unit,
    onConfirm: () -> Unit,
) {
    Card(modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_SEED_ROTATE_SECTION)) {
        Column(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                stringResource(R.string.admin_nest_page_rotate_seed_label),
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                stringResource(R.string.admin_nest_page_rotate_seed_desc),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (confirm == null) {
                Button(
                    onClick = onArm,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_SEED_ROTATE_BUTTON),
                ) { Text(stringResource(R.string.admin_nest_page_rotate_seed_button)) }
            } else {
                Text(
                    stringResource(R.string.admin_nest_page_rotate_seed_confirm_body),
                    style = MaterialTheme.typography.bodySmall,
                )
                // Roster-item / roster-reason are mutually exclusive
                // (ui.yaml's ordering rule): Loading/Failed show a reason,
                // never roster rows; Ready shows roster rows, and a reason
                // only when the nest withholds confirm.
                when (confirm) {
                    is AdminNestVM.SeedRotateConfirmState.Loading -> {
                        Text(
                            stringResource(R.string.admin_nest_page_rotate_seed_roster_loading),
                            style = MaterialTheme.typography.bodySmall,
                            modifier = Modifier.testTag(Ids.ADMIN_NEST_SEED_ROTATE_ROSTER_REASON),
                        )
                    }
                    is AdminNestVM.SeedRotateConfirmState.Failed -> {
                        Text(
                            confirm.message,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.error,
                            modifier = Modifier.testTag(Ids.ADMIN_NEST_SEED_ROTATE_ROSTER_REASON),
                        )
                    }
                    is AdminNestVM.SeedRotateConfirmState.Ready -> {
                        confirm.view.inheritors.forEach { inheritor ->
                            Text(
                                inheritor.label,
                                style = MaterialTheme.typography.bodyMedium,
                                modifier = Modifier.testTag(Ids.ADMIN_NEST_SEED_ROTATE_ROSTER_ITEM),
                            )
                        }
                        val reason = localized(confirm.view.blockedReason)
                        if (reason != null) {
                            Text(
                                reason,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.error,
                                modifier = Modifier.testTag(Ids.ADMIN_NEST_SEED_ROTATE_ROSTER_REASON),
                            )
                        }
                    }
                }
                // The confirm commits; the ARM button above declares nothing,
                // deliberately — arming resolves the inheritor roster through
                // `fauna.admin.admins.list`, a `Read`, which ruling 1 never
                // greys. Declaring it would gate nothing while reading as proof
                // the control is gated (web reached the same conclusion on this
                // exact section). The cancel beside it is pure local UI.
                val gate = faunaGate(
                    "fauna.admin.deployment_seed.rotate",
                    enabled = confirm is AdminNestVM.SeedRotateConfirmState.Ready &&
                        confirm.view.canConfirm,
                )
                Row(
                    modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    OutlinedButton(
                        onClick = onCancel,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_SEED_ROTATE_CANCEL_BUTTON),
                    ) { Text(stringResource(R.string.admin_nest_page_rotate_seed_cancel_button)) }
                    OutlinedButton(
                        onClick = onConfirm,
                        enabled = gate.enabled,
                        colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_SEED_ROTATE_CONFIRM_BUTTON),
                    ) { Text(stringResource(R.string.admin_nest_page_rotate_seed_confirm_button)) }
                }
                DisabledControlReasonText(gate.reason)
            }
            if (status != null) {
                SelectionContainer {
                    Text(
                        status,
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_SEED_ROTATE_STATUS),
                    )
                }
            }
        }
    }
}

// ── Outside-app sign-in keys (authorization-server.md § The issuer) ────────────
// The compromise response over the nest-held OAuth issuer key set and its
// second signer, the refresh-token secret: the served keys, the ordinary
// rotation (no confirm — nothing breaks, so its cost is stated beside it), and
// the two forced arms behind ONE shared inline confirm that states the armed
// arm's cost before dispatch. Paint only — every sentence comes from a shared
// fold ([issuerKeyRowLabel], [issuerKeyRotateCost], the confirm captured at arm
// time, the verdicts), and `AdminNestVM` refuses each gesture on the same test
// the `enabled` flags below read. Mirrors tui's `admin/nest.rs::oauth_elements`
// (the lead app) element for element.

@Composable
private fun OauthKeysSection(
    keys: AdminNestVM.OauthKeysRead,
    armed: AdminNestVM.OauthArmed?,
    status: String?,
    inFlight: Boolean,
    issuerKeyRowLabel: (FfiIssuerKeyRow, Long) -> LocalizedText,
    issuerKeyRotateCost: (FfiIssuerKeyView) -> LocalizedText,
    onRotate: () -> Unit,
    onArm: (FfiIssuerForcedArm) -> Unit,
    onCancel: () -> Unit,
    onConfirm: (FfiIssuerForcedArm) -> Unit,
) {
    val view = (keys as? AdminNestVM.OauthKeysRead.Ready)?.view
    // All three controls are live exactly when the set has answered and no
    // call is in flight — disabled, never hidden, beside the reason line
    // otherwise (the forced confirm could not name what it drops).
    val live = view != null && !inFlight

    Card(modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_OAUTH_SECTION)) {
        Column(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                stringResource(R.string.admin_nest_page_oauth_label),
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                stringResource(R.string.admin_nest_page_oauth_desc),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            // The key rows, painted ONLY from an answered read (the seed-rotate
            // roster's rule): "not asked yet" and "couldn't find out" get the
            // reason line instead, never an empty list that would read as "no
            // keys". Signer first, in the nest's own order — never re-sorted.
            when (keys) {
                is AdminNestVM.OauthKeysRead.Ready -> {
                    // The countdown is the point of a retired key's line, so it
                    // is counted against the wall clock at paint; the instant it
                    // counts to is the nest's own.
                    val nowSecs = System.currentTimeMillis() / 1000
                    keys.view.keys.forEach { row ->
                        Text(
                            localized(issuerKeyRowLabel(row, nowSecs)).orEmpty(),
                            style = MaterialTheme.typography.bodyMedium,
                            modifier = Modifier.testTag(Ids.ADMIN_NEST_OAUTH_KEY_ITEM),
                        )
                    }
                }
                is AdminNestVM.OauthKeysRead.Failed -> {
                    Text(
                        keys.reason,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.error,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_OAUTH_KEY_REASON),
                    )
                }
                AdminNestVM.OauthKeysRead.Unread -> {
                    Text(
                        stringResource(R.string.admin_nest_page_oauth_keys_loading),
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_OAUTH_KEY_REASON),
                    )
                }
            }

            // The ordinary arm states its cost beside itself: it has no confirm.
            if (view != null) {
                Text(
                    localized(issuerKeyRotateCost(view)).orEmpty(),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            // The ordinary arm commits on the press, so it declares. The two
            // arm buttons below dispatch nothing (arming is local) and declare
            // nothing — the confirm they open is what commits, and gates.
            val rotateGate = faunaGate("fauna.oauth.rotate_issuer_key", enabled = live)
            Button(
                onClick = onRotate,
                enabled = rotateGate.enabled,
                modifier = Modifier.testTag(Ids.ADMIN_NEST_OAUTH_ROTATE_BUTTON),
            ) { Text(stringResource(R.string.admin_nest_page_oauth_rotate_button)) }
            DisabledControlReasonText(rotateGate.reason)
            OutlinedButton(
                onClick = { onArm(FfiIssuerForcedArm.ISSUER_KEY) },
                enabled = live,
                colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
                modifier = Modifier.testTag(Ids.ADMIN_NEST_OAUTH_FORCE_ROTATE_BUTTON),
            ) { Text(stringResource(R.string.admin_nest_page_oauth_force_rotate_button)) }
            OutlinedButton(
                onClick = { onArm(FfiIssuerForcedArm.SESSION_SECRET) },
                enabled = live,
                colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
                modifier = Modifier.testTag(Ids.ADMIN_NEST_OAUTH_SECRET_FORCE_ROTATE_BUTTON),
            ) { Text(stringResource(R.string.admin_nest_page_oauth_secret_force_rotate_button)) }

            // The armed confirm renders the CAPTURED fold, and its confirm
            // carries the arm it was rendered for (the VM refuses a mismatch).
            if (armed != null) {
                Text(
                    localized(armed.confirm.summary).orEmpty(),
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_OAUTH_CONFIRM_SUMMARY),
                )
                // The confirm issues exactly the armed arm's kind, so it
                // declares that kind — both literals spelled out for the
                // offline-gate-kinds check, the discriminant choosing between
                // them (OfflineGate.kt's `faunaGate(if (…) "a" else "b")` shape).
                val confirmGate = faunaGate(
                    when (armed.arm) {
                        FfiIssuerForcedArm.ISSUER_KEY -> "fauna.oauth.force_rotate_issuer_key"
                        FfiIssuerForcedArm.SESSION_SECRET -> "fauna.oauth.force_rotate_session_secret"
                    }
                )
                Row(
                    modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    OutlinedButton(
                        onClick = onCancel,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_OAUTH_CANCEL_BUTTON),
                    ) { Text(stringResource(R.string.admin_nest_page_oauth_cancel_button)) }
                    OutlinedButton(
                        onClick = { onConfirm(armed.arm) },
                        enabled = confirmGate.enabled,
                        colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_OAUTH_CONFIRM_BUTTON),
                    ) { Text(localized(armed.confirm.confirmLabel).orEmpty()) }
                }
                DisabledControlReasonText(confirmGate.reason)
            }

            // The verdict, its own element — never the page's `error-message`:
            // every success here has consequences worth words, and a failure
            // must not claim nothing changed.
            if (status != null) {
                SelectionContainer {
                    Text(
                        status,
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_OAUTH_STATUS),
                    )
                }
            }
        }
    }
}

// ── Legal takedown (moderation.md § Legal takedown → Invocation surface) ───────
// The legal-compulsion console. Every gating/wording decision is the shared
// `fauna_client_moderation::takedown` fold ([takedownFormView]/
// `takedownVerdict`, pure) — this composable paints exactly what the fold
// hands back and wires the arm→confirm→dispatch shape; it decides nothing.
// Simpler than deployment-identity rotation above: no async intermediate, so
// the arm control's sensitivity + reason recompute on every recomposition.

@Composable
private fun TakedownSection(
    armed: AdminNestVM.TakedownArmed?,
    status: String?,
    takedownFormView: (String, Boolean, String, Boolean) -> com.fauna.ffi.FfiTakedownFormView,
    onArm: (String, Boolean, String, Boolean, com.fauna.ffi.FfiTakedownFormView) -> Unit,
    onCancel: () -> Unit,
    onConfirm: () -> Unit,
    prefill: com.fauna.ffi.FfiTakedownPrefill? = null,
    onPrefillConsumed: () -> Unit = {},
) {
    var contentId by remember { mutableStateOf("") }
    var conversation by remember { mutableStateOf(false) }
    var reference by remember { mutableStateOf("") }
    var restore by remember { mutableStateOf(false) }
    val view = remember(contentId, conversation, reference, restore) {
        takedownFormView(contentId, conversation, reference, restore)
    }

    // A report row's *open takedown* pre-fills the console (the draft fields are
    // local state, so the request arrives as a one-shot): the content id and kind
    // only — NO citation, so the console's own legal-reference guard still stands.
    LaunchedEffect(prefill) {
        prefill?.let {
            contentId = it.contentId
            conversation = it.conversation
            onPrefillConsumed()
        }
    }

    Card(modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_TAKEDOWN_SECTION)) {
        Column(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                stringResource(R.string.admin_nest_page_takedown_label),
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                stringResource(R.string.admin_nest_page_takedown_desc),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            OutlinedTextField(
                value = contentId,
                onValueChange = { contentId = it },
                label = { Text(stringResource(R.string.admin_nest_page_takedown_content_id_label)) },
                singleLine = true,
                enabled = armed == null,
                modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_TAKEDOWN_CONTENT_ID_INPUT),
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .selectable(
                        selected = !conversation,
                        enabled = armed == null,
                        role = Role.RadioButton,
                        onClick = { conversation = false },
                    )
                    .testTag(Ids.ADMIN_NEST_TAKEDOWN_TYPE_POST_RADIO),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                RadioButton(selected = !conversation, onClick = null, enabled = armed == null)
                Text(stringResource(R.string.admin_nest_page_takedown_type_post))
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .selectable(
                        selected = conversation,
                        enabled = armed == null,
                        role = Role.RadioButton,
                        onClick = { conversation = true },
                    )
                    .testTag(Ids.ADMIN_NEST_TAKEDOWN_TYPE_CONVERSATION_RADIO),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                RadioButton(selected = conversation, onClick = null, enabled = armed == null)
                Text(stringResource(R.string.admin_nest_page_takedown_type_conversation))
            }
            OutlinedTextField(
                value = reference,
                onValueChange = { reference = it },
                label = { Text(stringResource(R.string.admin_nest_page_takedown_reference_label)) },
                singleLine = true,
                enabled = armed == null,
                modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_TAKEDOWN_REFERENCE_INPUT),
            )
            Row(verticalAlignment = Alignment.CenterVertically) {
                Checkbox(
                    checked = restore,
                    onCheckedChange = { restore = it },
                    enabled = armed == null,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_TAKEDOWN_RESTORE_CHECKBOX),
                )
                Text(stringResource(R.string.admin_nest_page_takedown_restore_label))
            }
            if (armed == null) {
                // The button renders disabled with the fold's stated reason
                // (walk I5's spirit) — never a dead control with no reason.
                val gate = faunaGate("fauna.moderation.legal_takedown", enabled = view.canSubmit)
                Button(
                    onClick = { onArm(contentId, conversation, reference, restore, view) },
                    enabled = gate.enabled,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_TAKEDOWN_BUTTON),
                ) { Text(localized(view.armLabel) ?: "") }
                DisabledControlReasonText(gate.reason ?: localized(view.blockedReason))
            } else {
                Text(
                    localized(armed.view.confirmSummary) ?: "",
                    style = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.testTag(Ids.ADMIN_NEST_TAKEDOWN_CONFIRM_SUMMARY),
                )
                Row(
                    modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    val gate = faunaGate("fauna.moderation.legal_takedown")
                    OutlinedButton(
                        onClick = onCancel,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_TAKEDOWN_CANCEL_BUTTON),
                    ) { Text(stringResource(R.string.admin_nest_page_takedown_cancel_button)) }
                    OutlinedButton(
                        onClick = onConfirm,
                        enabled = gate.enabled,
                        colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_TAKEDOWN_CONFIRM_BUTTON),
                    ) { Text(localized(armed.view.confirmLabel) ?: "") }
                }
            }
            if (status != null) {
                SelectionContainer {
                    Text(
                        status,
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_TAKEDOWN_STATUS),
                    )
                }
            }
        }
    }
}

// ── Reports queue (moderation.md § User-initiated reporting → Where it lands) ──
// The open abuse reports, local and forwarded, oldest first — already worded by
// the shared `queue_row_view`. One flat `admin-nest-report-item` per row with its
// three levers: *open takedown* (posts and messages only — the shared
// `can_open_takedown`) pre-fills the console above with NO citation; *acted* /
// *dismiss* only RECORD the outcome (the reporter is told nothing more), over
// `fauna.moderation.abuse_report.resolve` — OnlineOnly, so each declares it.
// The empty line paints only off the `loaded` bit (loading is not empty,
// `ui/README.md` § List pages).

@Composable
private fun ReportsQueueSection(
    reports: AdminNestVM.ReportsState,
    onResolve: (com.fauna.ffi.FfiReportQueueRow, Boolean) -> Unit,
    onOpenTakedown: (com.fauna.ffi.FfiReportQueueRow) -> Unit,
    onBlock: (com.fauna.ffi.FfiReportQueueRow) -> Unit = {},
) {
    val context = androidx.compose.ui.platform.LocalContext.current
    Card(modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_REPORTS_SECTION)) {
        Column(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                stringResource(R.string.admin_nest_page_reports_label),
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                stringResource(R.string.admin_nest_page_reports_desc),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (!reports.loaded) {
                Text(
                    stringResource(R.string.admin_nest_page_reports_loading),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else if (reports.rows.isEmpty()) {
                Text(
                    stringResource(R.string.admin_nest_page_reports_empty),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            reports.rows.forEach { row ->
                key(row.reportId) {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(
                            AdminNestVM.reportLine(
                                row,
                                relativeTime = { ms -> ValueFormat.relativeTime(context, ms) },
                            ) { resolveLocalized(context, it).orEmpty() },
                            style = MaterialTheme.typography.bodySmall,
                            modifier = Modifier.testTag(Ids.ADMIN_NEST_REPORT_ITEM),
                        )
                        val gate = faunaGate("fauna.moderation.abuse_report.resolve")
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            if (row.canOpenTakedown) {
                                OutlinedButton(
                                    onClick = { onOpenTakedown(row) },
                                    modifier = Modifier.testTag(Ids.ADMIN_NEST_REPORT_OPEN_TAKEDOWN_BUTTON),
                                ) { Text(stringResource(R.string.admin_nest_page_reports_open_takedown)) }
                            }
                            OutlinedButton(
                                onClick = { onResolve(row, true) },
                                enabled = gate.enabled,
                                modifier = Modifier.testTag(Ids.ADMIN_NEST_REPORT_ACTED_BUTTON),
                            ) { Text(stringResource(R.string.admin_nest_page_reports_acted)) }
                            OutlinedButton(
                                onClick = { onResolve(row, false) },
                                enabled = gate.enabled,
                                modifier = Modifier.testTag(Ids.ADMIN_NEST_REPORT_DISMISS_BUTTON),
                            ) { Text(stringResource(R.string.admin_nest_page_reports_dismiss)) }
                            // The admin block: only an item subject arms it (the shared
                            // `can_block`); arming is local, so it declares no gate — the
                            // confirm below carries the kind.
                            if (row.canBlock) {
                                OutlinedButton(
                                    onClick = { onBlock(row) },
                                    modifier = Modifier.testTag(Ids.ADMIN_NEST_REPORT_BLOCK_BUTTON),
                                ) { Text(stringResource(R.string.admin_nest_page_block_arm_block)) }
                            }
                        }
                        DisabledControlReasonText(gate.reason)
                    }
                }
            }
            reports.status?.let {
                Text(it, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}

// ── Blocked items + the armed Block / Unblock confirm ─────────────────────────
// moderation.md § Admin block of a reported item. Paint only: every word is a
// shared `block` fold. The confirm renders the summary captured at arm time —
// verb, item and the report's reason — so a lever on another user's content is
// never confirmed blind; its button is the one `OnlineOnly` call.
@Composable
private fun BlockedItemsSection(
    blocked: AdminNestVM.BlockedState,
    onUnblock: (com.fauna.ffi.FfiBlockedRow) -> Unit,
    onCancel: () -> Unit,
    onConfirm: () -> Unit,
) {
    val context = androidx.compose.ui.platform.LocalContext.current
    Card(modifier = Modifier.fillMaxWidth().testTag(Ids.ADMIN_NEST_BLOCKED_SECTION)) {
        Column(
            modifier = Modifier.padding(16.dp).fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                stringResource(R.string.admin_nest_page_blocked_label),
                style = MaterialTheme.typography.titleMedium,
            )
            Text(
                stringResource(R.string.admin_nest_page_blocked_desc),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (!blocked.loaded) {
                Text(
                    stringResource(R.string.admin_nest_page_blocked_loading),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else if (blocked.rows.isEmpty()) {
                Text(
                    stringResource(R.string.admin_nest_page_blocked_empty),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            blocked.rows.forEach { row ->
                key(row.reportId) {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(
                            AdminNestVM.blockedLine(row) { resolveLocalized(context, it).orEmpty() },
                            style = MaterialTheme.typography.bodySmall,
                            modifier = Modifier.testTag(Ids.ADMIN_NEST_BLOCKED_ITEM),
                        )
                        OutlinedButton(
                            onClick = { onUnblock(row) },
                            enabled = row.unblock.canSubmit,
                            modifier = Modifier.testTag(Ids.ADMIN_NEST_BLOCKED_UNBLOCK_BUTTON),
                        ) { Text(resolveLocalized(context, row.unblock.armLabel).orEmpty()) }
                    }
                }
            }
            blocked.armed?.let { armed ->
                val gate = faunaGate("fauna.moderation.admin_block")
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(
                        armed.summary,
                        style = MaterialTheme.typography.bodyMedium,
                        modifier = Modifier.testTag(Ids.ADMIN_NEST_REPORT_BLOCK_CONFIRM_SUMMARY),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Button(
                            onClick = onConfirm,
                            enabled = gate.enabled,
                            modifier = Modifier.testTag(Ids.ADMIN_NEST_REPORT_BLOCK_CONFIRM_BUTTON),
                        ) { Text(armed.confirmLabel) }
                        OutlinedButton(
                            onClick = onCancel,
                            modifier = Modifier.testTag(Ids.ADMIN_NEST_REPORT_BLOCK_CANCEL_BUTTON),
                        ) { Text(stringResource(R.string.admin_nest_page_block_cancel_button)) }
                    }
                    DisabledControlReasonText(gate.reason)
                }
            }
            blocked.status?.let {
                Text(it, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}

// ── Danger zone — Factory reset ────────────────────────────────────────────────
// Moved off Settings (admin.md § Admin IA redesign): a nest-wide concern. The
// confirm button lives in a transient AlertDialog (ui.yaml optional_elements),
// present only while the dialog is open.

/**
 * Retire this server (`admin-nest-retire-section` / `-button`,
 * `nest-retirement.md` § Layout & flow). Opens the `nest_retire` page over this
 * live session; needs only a cloud token, so it is not nest-gated.
 */
@Composable
private fun RetireSection(onRetire: () -> Unit) {
    Column(modifier = Modifier.testTag(Ids.ADMIN_NEST_RETIRE_SECTION)) {
        Text(
            stringResource(R.string.admin_nest_page_retire_title),
            style = MaterialTheme.typography.titleMedium,
            modifier = Modifier.padding(vertical = 8.dp),
        )
        Text(
            stringResource(R.string.admin_nest_page_retire_desc),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(vertical = 4.dp),
        )
        OutlinedButton(
            onClick = onRetire,
            modifier = Modifier.testTag(Ids.ADMIN_NEST_RETIRE_BUTTON),
        ) { Text(stringResource(R.string.admin_nest_page_retire_button)) }
    }
}

@Composable
private fun FactoryResetSection(onFactoryReset: () -> Unit) {
    var showDialog by remember { mutableStateOf(false) }

    // ARMING IS LOCAL, the confirm commits — so the opener below stays live with
    // no nest and only the dialog's confirm declares. Declared out here rather
    // than inside the `confirmButton` slot so the dialog BODY can carry the
    // reason; a Compose `AlertDialog` slot would see the same verdict either way
    // (its sub-composition inherits CompositionLocals from where the dialog is
    // declared — the reason apple's rule 3, which polices exactly this position
    // for SwiftUI, has nothing to police on Compose), and that inheritance is
    // measured rather than assumed by
    // `OfflineGateTest.aGateDeclaredInsideAnAlertDialogSlotStillSeesTheState`.
    val gate = faunaGate("fauna.admin.factory_reset")

    Column(modifier = Modifier.testTag(Ids.ADMIN_FACTORY_RESET_SECTION)) {
        Text(
            stringResource(R.string.admin_settings_page_factory_reset_section),
            style = MaterialTheme.typography.titleMedium,
            modifier = Modifier.padding(vertical = 8.dp),
        )
        Text(
            stringResource(R.string.admin_settings_page_factory_reset_title),
            style = MaterialTheme.typography.bodyMedium,
        )
        Text(
            stringResource(R.string.admin_settings_page_factory_reset_desc),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(vertical = 4.dp),
        )
        OutlinedButton(
            onClick = { showDialog = true },
            colors = ButtonDefaults.outlinedButtonColors(contentColor = MaterialTheme.colorScheme.error),
            modifier = Modifier.testTag(Ids.ADMIN_FACTORY_RESET_BUTTON),
        ) {
            Text(stringResource(R.string.admin_settings_page_factory_reset_button))
        }
    }

    if (showDialog) {
        AlertDialog(
            onDismissRequest = { showDialog = false },
            title = { Text(stringResource(R.string.admin_settings_page_factory_reset_confirm_title)) },
            text = {
                Column {
                    Text(stringResource(R.string.admin_settings_page_factory_reset_confirm_body))
                    // The reason rides the dialog BODY rather than the button
                    // slot — a confirm slot has no room for a caption, and this
                    // is still beside the control the user is looking at
                    // (ui/README.md § Copy comprehensibility rule 5), never a
                    // global banner (§ R11 (account-data-plane.md § The ratified decisions)).
                    DisabledControlReasonText(gate.reason)
                }
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        showDialog = false
                        onFactoryReset()
                    },
                    enabled = gate.enabled,
                    colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error),
                    modifier = Modifier.testTag(Ids.ADMIN_FACTORY_RESET_CONFIRM_BUTTON),
                ) {
                    Text(stringResource(R.string.admin_settings_page_factory_reset_confirm_button))
                }
            },
            dismissButton = {
                TextButton(
                    onClick = { showDialog = false },
                    modifier = Modifier.testTag(Ids.ADMIN_FACTORY_RESET_CANCEL_BUTTON),
                ) {
                    Text(stringResource(R.string.admin_settings_page_factory_reset_cancel))
                }
            },
        )
    }
}

/**
 * The web-app origin and update-channel choices' shared answers (admin.md
 * § Errors & edge cases, *Role and state gates answer one `Possibility`
 * too*): `web_app_origin_set_possibility` / `update_channel_set_possibility`
 * over UniFFI, each over the read as the page holds it (`null` until it lands);
 * the web-app origin's is asked with the mode the press would take.
 * Injected so a Robolectric harness can stay off the native path.
 */
class AdminNestSetAnswers(
    val webAppOrigin: (FfiAdminWebAppOriginView?, FfiWebAppOrigin?) -> Possibility = { view, draft ->
        com.fauna.ffi.adminWebAppOriginSetPossibility(view, draft)
    },
    val updateChannel: (FfiAdminUpdateChannelView?) -> Possibility = {
        com.fauna.ffi.adminUpdateChannelSetPossibility(it)
    },
)
