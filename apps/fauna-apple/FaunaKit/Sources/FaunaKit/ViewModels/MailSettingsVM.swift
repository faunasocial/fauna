// Excised from the Fauna Kids build — a whole plane the kids flavor compiles
// out (family-safety.md § The account age band, the kids-app bullet, item (4)).
#if !FAUNA_KIDS
import SwiftUI

/// Shared view-model for the user-facing `mail-settings` page (macOS + iOS, one
/// FaunaKit VM). A thin proxy over the shared
/// `MailSettingsMachine` (UniFFI): the machine owns all state, RPC orchestration,
/// rotation resume, and MSEK persistence; this VM holds the latest
/// `MailSettingsSnapshot` as `@Observable` state and re-reads it after each
/// `hydrate` / `dispatch`. The machine is **pull-based** (no observer callback,
/// unlike `OnboardingMachine`), so there is no observer-box — re-assigning
/// `snapshot` is what drives SwiftUI re-render. Target state:
/// `docs/goal/ui/mail-settings.md`; behavior: `docs/goal/behavior/mail-credentials.md`.
@MainActor @Observable
public final class MailSettingsVM: MachineBackedVM {
    /// Latest snapshot; `nil` until `configure`. The view reads its fields
    /// (`enabled`, `credentials`, `mua`, `status`, `pendingRotation`, …).
    public internal(set) var snapshot: MailSettingsSnapshot?
    /// Page-level error surface (`error-message`) — carries both connect/build
    /// failures and the machine's own `snapshot.error`.
    public var errorMessage: String?
    public internal(set) var isLoading = false

    var machine: MailSettingsMachine?
    /// The `APIClient` the cached ``machine`` was built from. A machine is bound for
    /// life to the nest + identity of the `APIClient` that vended it, so caching it
    /// on `machine == nil` alone silently outlives a session change: the app builds a
    /// **fresh** `APIClient` whenever the session is re-pointed (a different nest, or
    /// a different account on the same nest), and a machine held across that keeps
    /// talking to the OLD nest — succeeding, against the wrong box. Re-vend whenever
    /// the identity differs (`!==` — reference identity covers both axes at once).
    private var configuredApi: APIClient?
    /// Logged-in handle, substituted into each credential's `mua_username`
    /// template via the shared `resolveMuaUsername` (priority #2).
    private var handle: String = ""

    public init() {}

    public var enabled: Bool { snapshot?.enabled ?? false }

    /// CalDAV (calendar) enablement — independent of `enabled` (email). Gates only the
    /// CalDAV *connection-detail rows* in the MUA block; the page's shared surfaces gate
    /// on `credentialManagementReachable` below. Mirrors the linux `snap.caldav_enabled`
    /// / windows `snap.caldavEnabled` reads.
    public var caldavEnabled: Bool { snapshot?.caldavEnabled ?? false }

    /// Whether the credential-management surfaces are reachable —
    /// `enabled || caldav_enabled || carddav_enabled || serves_webdav_set`, computed
    /// **once in shared Rust** and simply READ here: every app reads the field rather
    /// than re-deriving the disjunction, so a future DAV sibling widens it in one place
    /// (`mail-settings.md` § Credential-management reachability; priority #2/#4).
    ///
    /// Every protocol rides the one shared MSEK + `default` bridge credential, so an
    /// actor reaching Fauna over *any* of them needs this page's credential section.
    public var credentialManagementReachable: Bool {
        snapshot?.credentialManagementReachable ?? false
    }

    /// The credential section's shared answer over that field
    /// (`mail-settings.md` § Errors & edge cases, *The in-page predicates*;
    /// `ui/README.md` § Offer only what is possible, rule 6): absent before the
    /// first read (nothing painted yet, as tui) and on a box that can never
    /// serve mail, blocked naming the enable toggle while mail is off and
    /// nothing else reaches the credential, possible otherwise. The view
    /// paints from this, never from the bare field.
    public var credentialManagementAnswer: Possibility {
        guard let snapshot else { return .absent }
        return mailSettingsCredentialManagementPossibility(snapshot: snapshot)
    }

    // MARK: - Controls wait for their reads (mail-settings.md § Errors & edge cases)

    /// The enable toggle's answer (`mail-settings.md` § Errors & edge cases,
    /// *Controls wait for their reads*): the shared
    /// `MailSettingsSnapshot::enable_toggle_possibility` — blocked *still
    /// loading* until the first hydrate resolves, so the enable form never
    /// opens on the never-read "off", then blocked with the unavailable notice
    /// for a turn-on on a box that cannot serve mail. Before the machine exists
    /// the read has not started; a never-built machine is `dispatch`'s
    /// refusal, never a "still loading" that would never end.
    public var enableAnswer: Possibility {
        guard let snapshot else { return readPossibility(read: .pending) }
        return mailSettingsEnableTogglePossibility(snapshot: snapshot)
    }

    /// The forward-all read and the automatic reply's read, each held beside
    /// the read it tracks (tui's `forward_all_read` / `autorespond_read`): an
    /// empty pre-read draft never clears a forward and never writes a reply
    /// filter. The hourly limit's commit waits for its own read, which brings
    /// its ceiling (§ *The in-page predicates*).
    var forwardAllRead = PageRead()
    var forwardPerHourRead = PageRead()
    var autorespondRead = PageRead()

    /// The forward-all input's and commit's answer.
    public var forwardAllAnswer: Possibility { forwardAllRead.possibility }
    /// The hourly forwarding limit's commit answer.
    public var forwardPerHourAnswer: Possibility { forwardPerHourRead.possibility }
    /// The automatic reply's toggle and message answer.
    public var autorespondAnswer: Possibility { autorespondRead.possibility }

    // MARK: - Rotate keys (mail-settings.md § Errors & edge cases)

    /// This app's own rotation is running — set for the life of
    /// ``startRotation(excludedCredentials:)``'s dispatch (tui's
    /// `rotation_in_flight`, linux's `w.rotation_in_flight`).
    public internal(set) var rotationInFlight = false

    /// `mail-settings-rotate-keys-button`'s and the rotate confirm's answer:
    /// the shared `mail_settings_rotate_keys_possibility` — blocked *still
    /// saving* while a rotation runs (this app's own, or one the snapshot
    /// reports running) and with `mail_settings.rotate_pending` while an
    /// interrupted one waits for the banner's Resume (`mail-settings.md`
    /// § Errors & edge cases, *The in-page predicates*; linux's
    /// `rotate_answer`). Before the first read the page has nothing to rotate.
    public var rotateKeysAnswer: Possibility {
        guard let snapshot else { return readPossibility(read: .pending) }
        var inFlight = rotationInFlight
        if case .rotationInProgress = snapshot.status { inFlight = true }
        return mailSettingsRotateKeysPossibility(snapshot: snapshot, inFlight: inFlight)
    }

    /// The rotate confirm: asks the same answer the paint asked (rule 7),
    /// refusing with its reason on `error-message`, then runs the rotation.
    public func startRotation(excludedCredentials: [String]) async {
        if refusePress(rotateKeysAnswer, errorMessage: &errorMessage) { return }
        rotationInFlight = true
        defer { rotationInFlight = false }
        await dispatch(.startRotation(excludedCredentials: excludedCredentials))
    }

    /// Whether THIS actor serves ≥1 folder over WebDAV — the per-actor serve state that
    /// gates the `mail-settings-mua-webdav-url` row. Deliberately NOT the deployment-wide
    /// `webdav_enabled` toggle, which defaults ON for a real-domain box (so gating on it
    /// would show a dead mount URL to every actor) and is `Admin`-only to read, while this
    /// is a `User`-class page (`mail-settings.md` § WebDAV files).
    public var servesWebdavSet: Bool { snapshot?.servesWebdavSet ?? false }

    /// Vend the machine from APIClient and load the latest snapshot. The machine
    /// is built once (idempotent); **`hydrate()` runs on every call** so the page
    /// re-fetches the `fauna.state.mail` entries each time it (re)appears — the view drives this
    /// from `.task`, which SwiftUI re-runs on every appear. This refresh-on-show
    /// is load-bearing: a mail-state change made *after* the first build —
    /// notably the background non-admin first-setup auto-mint
    /// (`provision_mail_at_first_setup`, which mints on a *separate* machine
    /// instance) — is invisible to a stale build-time snapshot until the page
    /// re-fetches; without it the auto-minted credential and its one-time
    /// generated password never surface in the minting session
    /// (`mail-credentials.md` § Auto-enable). Mirrors the linux `connect_map`
    /// refresh-on-show (`apps/fauna-linux/src/settings/mail.rs`).
    public func configure(api: APIClient, handle: String) async {
        self.handle = handle
        if machine == nil || configuredApi !== api {
            do {
                let m = try await api.mailSettingsMachine()
                machine = m
                configuredApi = api
                snapshot = m.snapshot()
            } catch {
                errorMessage = DisplayError.message(error)
                return
            }
        }
        await hydrate()
    }

    /// Refresh from the nest (page mount + after the account-plane watcher fires).
    /// Shared plumbing — `MachineBackedVM.hydrateFromMachine()`.
    public func hydrate() async {
        await hydrateFromMachine()
        await loadForwarding()
        await loadAccount()
    }

    /// The account-store edges' re-read (`mail-settings.md` § Errors & edge
    /// cases, *Controls wait for their reads*; the view's `.onStoreReady`, and
    /// its `.onStoreChange` for a read still refused after that edge — the
    /// sync agent's first listing landing later, as the store's change
    /// notice): a
    /// visit hydrate made in the seconds after sign-in met no account store,
    /// waited out the ledger-ready wait and was refused not-ready
    /// (`common.needs_nest`), so the enable toggle stays blocked *still
    /// loading* — waiting alone must make it live, never a second visit. The
    /// machine's LIVE snapshot decides (its `read`), so a read that has
    /// resolved is not read twice. tui's twins are `store_ready_reread` and
    /// `App::store_changed_settings_ops`.
    func rereadIfUnread() async {
        guard let machine, !machine.snapshot().read else { return }
        await hydrate()
    }

    /// The aftermath's settle hook (`FaunaClient.mailSettledGeneration`): re-hydrate
    /// the mounted machine so a mail burn that finished while the page was open
    /// shows its rows as revoked. A VM `configure` never ran for has no machine
    /// and stays untouched — the page's own `.task` hydrates it on first show.
    func rehydrateOnSettle() async {
        guard machine != nil else { return }
        await hydrate()
    }

    // MARK: - Forwarding (mail-forwarding.md)

    /// The two Forwarding inputs' drafts. Typing writes only the draft; Enter
    /// commits (`commitForwardAllTo` / `commitForwardPerHour`) and the field then
    /// repaints from the value the nest kept.
    public var forwardAllToDraft = ""
    public var forwardPerHourDraft = ""
    /// The nest's ceiling for the hourly limit (0 until loaded).
    public internal(set) var forwardPerHourCeiling: UInt32 = 0

    /// Read both settings into the drafts. Shown only while mail is enabled, so
    /// nothing is fetched otherwise. Each read is tracked on its own, so its
    /// control waits for it alone.
    private func loadForwarding() async {
        guard enabled, let api = configuredApi else { return }
        do {
            forwardAllToDraft = try await api.forwardAllToGet() ?? ""
            forwardAllRead.resolved()
        } catch {
            errorMessage = DisplayError.message(error)
            forwardAllRead.failed()
        }
        do {
            let hourly = try await api.forwardPerHourGet()
            forwardPerHourDraft = String(hourly.value)
            forwardPerHourCeiling = hourly.ceiling
            forwardPerHourRead.resolved()
        } catch {
            errorMessage = DisplayError.message(error)
            forwardPerHourRead.failed()
        }
    }

    /// Enter on the forward-all field: the shared parser decides, a refusal shows
    /// on the page's `error-message` and sends nothing.
    public func commitForwardAllTo() async {
        if refusePress(forwardAllAnswer, errorMessage: &errorMessage) { return }
        guard let api = configuredApi else {
            errorMessage = L.errors.notConnectedToNest
            return
        }
        let address: String?
        switch forwardAllToDraftOutcome(draft: forwardAllToDraft) {
        case .clear: address = nil
        case .set(let a): address = a
        case .refused(let message):
            errorMessage = renderLocalizedText(message)
            return
        }
        do {
            forwardAllToDraft = try await api.forwardAllToSet(address) ?? ""
            errorMessage = nil
        } catch {
            errorMessage = DisplayError.message(error)
        }
    }

    /// Enter on the hourly-limit field; same shape as `commitForwardAllTo`.
    public func commitForwardPerHour() async {
        if refusePress(forwardPerHourAnswer, errorMessage: &errorMessage) { return }
        guard let api = configuredApi else {
            errorMessage = L.errors.notConnectedToNest
            return
        }
        let value: UInt32
        switch forwardPerHourDraftOutcome(draft: forwardPerHourDraft, ceiling: forwardPerHourCeiling) {
        case .value(let v): value = v
        case .refused(let message):
            errorMessage = renderLocalizedText(message)
            return
        }
        do {
            let kept = try await api.forwardPerHourSet(value)
            forwardPerHourDraft = String(kept.value)
            forwardPerHourCeiling = kept.ceiling
            errorMessage = nil
        } catch {
            errorMessage = DisplayError.message(error)
        }
    }

    /// The hourly-limit subtitle, from the shared hint (names the ceiling).
    public var forwardPerHourHintText: String {
        renderLocalizedText(forwardPerHourHint(ceiling: forwardPerHourCeiling))
    }

    // MARK: - Receive / send, automatic reply, quota (mail-policy-config.md § Tier 3)

    /// The receive / send switches as the nest last returned them; `nil` until
    /// the first read, so neither toggle renders before it. Non-optimistic: only
    /// a nest re-read ever writes it, never the tap.
    public internal(set) var switches: MailSwitches?
    /// The automatic reply as the nest last returned it; `nil` until read.
    public internal(set) var autorespond: FfiAutoRespond?
    /// The `mail-settings-autorespond-message-input` draft; Enter commits it.
    public var autorespondMessageDraft = ""
    /// The mailbox figures behind the quota readout and the over-quota notice.
    public internal(set) var quotas: MailQuotas?

    /// Read the switches, the reply and the quotas (tui's `MailAccountRead`).
    /// Shown only while mail is enabled, so nothing is fetched otherwise; a
    /// failed part keeps what it had.
    private func loadAccount() async {
        guard enabled, let api = configuredApi else { return }
        if let s = try? await api.mailSwitchesGet() { switches = s }
        do {
            publishAutorespond(try await api.autorespondGet())
            autorespondRead.resolved()
        } catch {
            autorespondRead.failed()
        }
        if let q = try? await api.mailQuotasGet() { quotas = q }
    }

    /// An off reply carries no body: keep the user's draft rather than blanking
    /// it, so turning the reply back on sends the last words.
    private func publishAutorespond(_ reply: FfiAutoRespond) {
        autorespond = reply
        if reply.enabled { autorespondMessageDraft = reply.message }
    }

    /// Flip one switch; the toggles repaint from the nest's re-read.
    public func toggleReceive() async {
        guard let current = switches else { return }
        await setSwitches(receive: !current.receiveEnabled, send: nil)
    }

    public func toggleSend() async {
        guard let current = switches else { return }
        await setSwitches(receive: nil, send: !current.sendEnabled)
    }

    /// Flip the scan-result-row switch; hiding is shared Rust, the app only
    /// writes the flipped value and repaints from the re-read.
    public func toggleScanResultVisible() async {
        guard let current = switches else { return }
        guard let api = configuredApi else {
            errorMessage = L.errors.notConnectedToNest
            return
        }
        do {
            switches = try await api.mailScanResultVisibleSet(!current.scanResultVisible)
            errorMessage = nil
        } catch {
            errorMessage = DisplayError.message(error)
        }
    }

    private func setSwitches(receive: Bool?, send: Bool?) async {
        guard let api = configuredApi else {
            errorMessage = L.errors.notConnectedToNest
            return
        }
        do {
            switches = try await api.mailSwitchesSet(receive: receive, send: send)
            errorMessage = nil
        } catch {
            errorMessage = DisplayError.message(error)
        }
    }

    /// The reply's toggle: on clears it; off commits the draft, which turns it on.
    public func toggleAutorespond() async {
        if refusePress(autorespondAnswer, errorMessage: &errorMessage) { return }
        guard autorespond?.enabled == true else {
            await commitAutorespondMessage()
            return
        }
        guard let api = configuredApi else {
            errorMessage = L.errors.notConnectedToNest
            return
        }
        do {
            try await api.autorespondClear()
            publishAutorespond(try await api.autorespondGet())
            errorMessage = nil
        } catch {
            errorMessage = DisplayError.message(error)
        }
    }

    /// Enter on the reply's message: the shared parser refuses a blank draft on
    /// the page's `error-message` and sends nothing; otherwise the reply is set
    /// (and so turned on) and re-read.
    public func commitAutorespondMessage() async {
        if refusePress(autorespondAnswer, errorMessage: &errorMessage) { return }
        guard let api = configuredApi else {
            errorMessage = L.errors.notConnectedToNest
            return
        }
        let text: String
        switch autorespondMessageDraftOutcome(draft: autorespondMessageDraft) {
        case .set(let t): text = t
        case .refused(let message):
            errorMessage = renderLocalizedText(message)
            return
        }
        do {
            try await api.autorespondSet(text)
            publishAutorespond(try await api.autorespondGet())
            errorMessage = nil
        } catch {
            errorMessage = DisplayError.message(error)
        }
    }

    /// The `mail-settings-mailbox-quota` readout; `nil` until the first read.
    public var mailboxQuotaText: String? {
        quotas.map { ValueFormat.mailQuotaText(mailQuotaDisplayOf(quotas: $0)) }
    }

    /// The `mail-settings-submission-quota` readout (recipients used today of the
    /// daily sending allowance), from the same read; `nil` until it arrives.
    public var submissionQuotaText: String? {
        quotas.map { renderLocalizedText(mailSubmissionQuotaDisplayOf(quotas: $0)) }
    }

    /// The `mail-settings-over-quota-notice`; `nil` unless a limit has run out.
    public var overQuotaNoticeText: String? {
        quotas.flatMap { mailOverQuotaNoticeOf(quotas: $0) }.map(renderLocalizedText)
    }

    /// Dispatch a user action; the machine runs it to completion (or records an
    /// error on the snapshot), then we re-read.
    public func dispatch(_ action: MailSettingsAction) async {
        // No machine ⇒ `configure` never ran (its view's `.task` guard-returns when the
        // app has no `FaunaClient`) or it threw. Either way the user's click does
        // NOTHING, and returning quietly renders that as a no-op behind an empty error
        // banner — the failure mode that made this page's mint look like a nest bug for
        // two sessions. A gesture that cannot reach the nest must SAY so.
        guard let machine else {
            errorMessage = L.errors.notConnectedToNest
            return
        }
        // The enable form's submit asks the enable toggle's answer again
        // (rule 6): nothing reaches the nest before the first hydrate.
        if case .enableMail = action, refusePress(enableAnswer, errorMessage: &errorMessage) { return }
        isLoading = true
        defer { isLoading = false }
        // A throw here must never be silent: the machine records most failures on the
        // snapshot, but a transport-level throw leaves `snapshot.error` nil, so
        // discarding it (`try?`) rendered a failed enable/add as a no-op with an empty
        // error banner — the mint just never happened and nothing said why.
        var thrown: Error?
        // The status line paints the machine's LIVE status (`mail-settings.md`
        // § Status indicator), so "Syncing mail credentials…" and the rotate
        // button's disabled state show while the change is still running. A
        // snapshot folded only when the dispatch returns would never show them,
        // so re-read it on a short tick for the dispatch's whole life.
        let livePoll = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 150_000_000)
                if Task.isCancelled { break }
                self?.snapshot = machine.snapshot()
            }
        }
        do { try await machine.dispatch(action: action) }
        catch { thrown = error }
        livePoll.cancel()
        let snap = machine.snapshot()
        snapshot = snap
        errorMessage = snap.error ?? thrown.map { "\($0)" }
        // Enabling mail from this page reveals the Forwarding section mid-visit.
        if enabled && forwardPerHourRead.state != .resolved { await loadForwarding() }
        if enabled && switches == nil { await loadAccount() }
    }

    // The credentials list's row reads (the secret reveal, the substituted MUA
    // login) moved with the rows to the Connected apps page (`ConnectedAppsVM`,
    // mail-settings.md § Where the credential rows render): the machine's own
    // `revealCredentialSecret` is reached there through `ConnectedAppsMachine`.
}
#endif // !FAUNA_KIDS
