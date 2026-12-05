import SwiftUI

/// The contents of an open thread — `thread-header` strip, scrollable bubble
/// stream with `subject-divider`s interleaved, an `error-message` banner (when a
/// send failed), and the inline `dm-compose-bar`. Renders entirely off the
/// `ThreadDetail` snapshot; every mutation goes back through `ConversationsVM` —
/// except mark-as-spam, which is orthogonal to conversation state (a
/// `MailSettingsMachine` write, not a `ConversationsManager` one) and dispatches
/// straight to `client.api.markMessageAsSpam`. Hosts the rename, add-participant
/// and room-settings `.sheet` overlays. Shared by the macOS + iOS conversations views — macOS
/// embeds it in the detail pane of the `NavigationSplitView`, iOS in a pushed
/// `NavigationStack` screen; the body is identical.
public struct ThreadDetailView: View {
    /// The thread as the shell last read it — the IDENTITY of what is open
    /// (its `threadId`) and the fallback while the manager no longer lists it.
    /// It is never what paints: the body re-reads the live snapshot itself.
    public let detail: ThreadDetail
    public let showsPageError: Bool
    public var onOpenRoomPost: ((String, String?) -> Void)?

    public init(
        detail: ThreadDetail, showsPageError: Bool = false,
        onOpenRoomPost: ((String, String?) -> Void)? = nil
    ) {
        self.detail = detail
        self.showsPageError = showsPageError
        self.onOpenRoomPost = onOpenRoomPost
    }

    @Environment(ConversationsVM.self) private var vm

    /// Paints off the LIVE `vm.detail(threadId)`, read in this view's own body,
    /// never off the copy the shell handed in. The two differ whenever the
    /// shell's body does not re-run on a manager change while this one does:
    /// iOS's pushed `NavigationStack` destination is that case — the late
    /// red where the page's `error-message` (read live off
    /// `vm.pageError`) repainted a refused removal while every
    /// `thread-member-chip` still painted, and still removed, the roster as it
    /// stood at the push. `vm.detail` reads the observer tick, so this body is
    /// re-run on every manager change whoever its parent is, and macOS's
    /// split-view pane (which happened to re-run its parent too) paints the
    /// same thing it always did.
    public var body: some View {
        ThreadDetailContent(
            detail: vm.detail(detail.threadId) ?? detail,
            showsPageError: showsPageError,
            onOpenRoomPost: onOpenRoomPost)
    }
}

/// The open thread's contents, drawn off one `ThreadDetail` snapshot — the
/// live one ``ThreadDetailView`` resolves on every pass.
private struct ThreadDetailContent: View {
    let detail: ThreadDetail
    /// Whether this view carries the PAGE-level error (`ConversationsVM.pageError`
    /// — a refused add-participant, a failed rename) as well as the send error.
    /// Only a shell whose list pane is off screen while a thread is open passes
    /// `true`: iOS's pushed screen, where the list's own banner is hidden under
    /// the push and a refusal stamped while the thread is open would otherwise
    /// reach no visible `error-message` at all. macOS keeps the list pane and its
    /// banner beside the thread, so it passes `false` — two banners would be two
    /// `error-message` elements on one page.
    let showsPageError: Bool
    /// A room-search POST hit's destination (`room-search.md` § The surface →
    /// *Opening a hit*): the shell switches to its feed page and parks the post id
    /// with the room's `homeNestUrl` (non-nil iff the room is homed on another
    /// nest) on `FeedVM.pendingPostOpen`/`pendingPostOpenHome`, which resolves it
    /// through `resolve_post_from`. The page switch is per shell (macOS sidebar,
    /// iOS tab), so it rides in as a closure; `nil` (the kids build, which has no
    /// feed) leaves a post hit inert.
    var onOpenRoomPost: ((String, String?) -> Void)?

    @Environment(ConversationsVM.self) private var vm
    @Environment(FaunaClient.self) private var client: FaunaClient?
    /// The app-scoped content-policy cache (family-safety.md § Content policy),
    /// injected at each shell's app root. One cache serves the feed and this
    /// surface, so the two can never drift on how a floor is enforced. Optional
    /// so previews and view tests render without it (⇒ enforce nothing).
    @Environment(ContentPolicyStore.self) private var contentPolicy: ContentPolicyStore?
    /// The page's header has scrolled away with the messages in a short window
    /// (`faunaShortWindowHeader()`, ui/README.md § Navigation model → *Floors —
    /// width and height*): the thread header goes with the navigation bar.
    @Environment(\.faunaHeaderScrolledAway) private var headerScrolledAway
    @State private var renameRequest: RenameRequest?
    /// The open room policy editor, seeded at the moment its door was pressed
    /// (`roomSettingsSeed` — `nil` on a non-room, or on a policy-less room
    /// without the local remove, so nothing opens; a bridged room opens it for
    /// the walk-out and the remove alone).
    @State private var roomSettingsRequest: RoomSettingsRequest?
    /// The viewer's muted-keyword list (moderation.md § Muted keywords) is the
    /// process-held ``MutedWordsHolder`` — the one copy the notifications page
    /// and the knock toast read too (notifications.md § Muted words). It is
    /// re-read whenever a DIFFERENT thread opens (`.task(id: detail.threadId)`),
    /// which is where another device's mute reaches this process, and threaded
    /// down to every bubble so the collapse check stays a dumb render.
    private var mutedKeywords: [MutedKeyword] { MutedWordsHolder.shared.words }

    private struct RenameRequest: Identifiable { let id: ThreadId; let current: String }
    private struct RoomSettingsRequest: Identifiable {
        let id: ThreadId
        let detail: ThreadDetail
        let seed: RoomSettingsDraft
    }

    private func openRoomSettings() {
        guard let seed = roomSettingsSeed(detail: detail) else { return }
        roomSettingsRequest = RoomSettingsRequest(id: detail.threadId, detail: detail, seed: seed)
    }

    /// `error-message` text — the manager's send failure, falling back to a
    /// client-glue error the snapshot cannot carry (a failed attach read).
    /// Mirrors `FeedVM.errorMessage`'s snapshot-then-client-glue precedence.
    private var sendError: String {
        composeSendOrClientError(detail.compose.sendState, clientError: vm.clientErrorMessage)
    }

    /// The one `error-message` this view paints: the send error, else — only
    /// where `showsPageError` — the page's own error. One banner, never two.
    private var bannerError: String {
        if !sendError.isEmpty || !showsPageError { return sendError }
        return vm.pageError
    }

    /// `dm-reply-preview` — the shared `reply_preview` record rendered as
    /// "{sender}: {excerpt}", the text tui, linux and web paint. Apps render the
    /// record, never derive it (`conversations.md` § Where logic lives → *Reply
    /// preview*): `nil` when no reply is armed or the answered message is outside
    /// the fetched window. Re-read on every render the snapshot drives, since
    /// `detail.compose.replyTo` changing is what re-renders this view.
    private var replyPreviewText: String? {
        guard detail.compose.replyTo != nil,
              let preview = vm.replyPreview(detail.threadId) else { return nil }
        return "\(preview.senderDisplay): \(preview.excerpt)"
    }

    /// The post-succession review marks for this thread's chips
    /// (`thread-member-unattested-mark`/`-keep-button`,
    /// `succession-aftermath.md` § Propagation), off the app-wide CACHED
    /// roster (`client.memberReviewRoster` — never a fresh read per repaint,
    /// a thread header paints far more often than the ledger changes). `[]`
    /// before `client` is up, which paints no marks — the honest state before
    /// the roster has ever loaded.
    private var memberReviewMarks: [Data?] {
        guard let client else { return [] }
        return (try? client.api.memberReviewMarksForThread(
            manager: vm.manager, threadId: detail.threadId, roster: client.memberReviewRoster))
            ?? []
    }

    /// `thread-member-keep-button` — orthogonal to conversation state, so it
    /// dispatches straight to `client.api`, the same shape `onMarkAsSpam`
    /// above uses for its own orthogonal write. Re-reads the shared roster
    /// after, so every other painted mark (this thread's other chips, the
    /// contacts badge) clears in step. A failed write or re-read says so on
    /// `error-message` (`settings.recovery_kit.review_keep_failed`), the mark
    /// staying — never log-only (`conversations.md` § Errors & edge cases →
    /// *The new-thread composer offers only what it can send*; tui's
    /// `Outcome::MemberReviews`).
    private func keepMemberReview(person: Data) {
        guard let client else { return }
        Task {
            do {
                _ = try await client.api.memberReviewKeep(person: person)
                try await client.refreshMemberReviewRoster()
            } catch {
                vm.clientErrorMessage = memberKeepFailureText(detail: error.localizedDescription)
            }
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            if !headerScrolledAway {
                ThreadHeader(
                    detail: detail,
                    marks: memberReviewMarks,
                    onAddParticipant: { vm.openAddParticipant(detail.threadId) },
                    onRename: { renameRequest = RenameRequest(id: detail.threadId, current: detail.label) },
                    onRoomSettings: { openRoomSettings() },
                    // `room-search-button` — opens/closes the strip on the manager
                    // (view state on the detail, never a draft here).
                    onRoomSearch: {
                        if detail.room?.search != nil { vm.closeRoomSearch(detail.threadId) }
                        else { vm.openRoomSearch(detail.threadId) }
                    },
                    onKeepMember: { keepMemberReview(person: $0) },
                    // `thread-member-chip[i]` → `manager.remove_participant` on a
                    // membership-change-capable thread. Async (a FaunaMls group
                    // posts an MLS Commit), driven off the same `vm` seam every
                    // other header mutation uses; a failure surfaces on
                    // `error-message` through the manager snapshot, which is where
                    // `conversations.md` § the element table puts it.
                    onRemoveMember: { addr in
                        Task { await vm.removeParticipant(detail.threadId, addr) }
                    }
                )
            }

            // The room's search strip, then — once a query is submitted — its rows in
            // the message stream's place (`room-search.md` § The surface).
            let roomSearch = detail.room?.search
            if roomSearch != nil {
                RoomSearchStrip(onSubmit: { query in
                    Task { await vm.roomSearch(detail.threadId, query) }
                })
            }
            if roomSearchReplacesStream(roomSearch), let roomSearch {
                RoomSearchResults(search: roomSearch, onOpenHit: openRoomSearchHit)
                    .frame(maxHeight: .infinity)
            } else {
                messageStream
            }

            if !bannerError.isEmpty {
                ErrorBanner(message: bannerError)
                    .padding(.horizontal, 12)
            }

            Divider()

            composeBar
        }
        .sheet(item: $renameRequest) { req in
            RenameSheet(threadId: req.id, current: req.current)
        }
        // The room policy editor — `room_settings`. The sheet is bound to state
        // this view owns, and only the editor's own verdict clears it: `onClose`
        // fires once every staged commit landed (`RoomSettingsSheet.save`), or
        // on Cancel; a refusal keeps it open.
        .sheet(item: $roomSettingsRequest) { req in
            RoomSettingsSheet(detail: req.detail, seed: req.seed, onClose: { roomSettingsRequest = nil })
        }
        .sheet(isPresented: addParticipantPresented) {
            if let ap = vm.addParticipant { AddParticipantSheet(state: ap) }
        }
        // The unsent tick (account-offline-mutation.md § The unsent-changes
        // surface): while a conversation shows, re-read its queued own copies,
        // which the runtime's generic drain moves without telling the app.
        .unsentRefresh { await vm.refreshUnsentSends() }
        .task(id: detail.threadId) {
            // A mail thread to one of the account's own lists shows the
            // list-send texts on its compose (`mail-mass-mailing.md` §
            // Composing a list message).
            await vm.refreshListSend(detail.threadId)
            // Each received mail message's scan verdict row, read once per
            // opened thread (`mail-content-scanning.md` § User sees their own
            // message's row) — the snapshot then carries `scanResultLines`.
            await vm.refreshMessageScanResults(detail.threadId)
            // And the alias each received mail message arrived on
            // (`mail-aliases.md` § Label) — `deliveredTo` on the snapshot.
            await vm.refreshDeliveredAliases(detail.threadId)
            // And the queue row each of the author's own withheld messages
            // matches (`dm-message-withheld-badge`).
            await vm.refreshWithheldMessages(detail.threadId)
            guard let client else { return }
            await MutedWordsHolder.shared.refresh(api: client.api)
        }
    }

    /// A hit opens through its typed target (`room-search.md` § The surface →
    /// *Opening a hit*): a message hit through `select_thread_and_message` (the
    /// manager closes the strip and lands the selection; the detail's
    /// selected-message scroll brings the row into view), a post hit through the
    /// shell's feed door with the room's home.
    private func openRoomSearchHit(_ nav: RoomSearchNav) {
        switch nav {
        case .message(let threadId, let messageId):
            vm.selectThreadAndMessage(threadId, messageId)
        case .post(let postId, let homeNestUrl):
            onOpenRoomPost?(postId, homeNestUrl)
        }
    }

    private var messageStream: some View {
        Group {
            // `ScrollViewReader` is what makes the selected-message deep link worth
            // having (`conversations.md` § The selected message) — the mark alone
            // is silent if the matched row is scrolled off-screen. `LazyVStack`
            // supports `scrollTo` for a not-yet-realized row (Apple's documented
            // use case), so no artificial delay is needed.
            ScrollViewReader { scrollProxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 8) {
                        ForEach(detail.messages, id: \.messageId) { msg in
                            if let subject = msg.subjectLine {
                                SubjectDivider(subject: subject)
                            }
                            DmMessageBubble(
                                message: msg,
                                capabilities: detail.capabilities,
                                mutedKeywords: mutedKeywords,
                                contentPolicy: contentPolicy?.inputs ?? ContentPolicyInputs(),
                                selectedMessageId: detail.selectedMessageId,
                                onReply: { vm.startReply(detail.threadId, $0, replyAll: $1) },
                                loadAttachment: { vm.attachmentBytes($0) },
                                attachmentResidency: vm.attachmentResidency(msg),
                                onRevealRemoteImages: { mid in
                                    #if !FAUNA_KIDS
                                    vm.revealRemoteImages(mid)
                                    #endif
                                },
                                onAppealWithheld: { contentId in
                                    PendingAppealStore.set(contentId)
                                    NotificationCenter.default.post(name: .faunaOpenModerationAppeal, object: nil)
                                },
                                onToggleReaction: { mid, emoji in
                                    Task { await vm.toggleReaction(detail.threadId, mid, emoji) }
                                },
                                onDeleteMessage: { mid in
                                    Task { await vm.deleteMessage(detail.threadId, mid) }
                                },
                                onRetryQueuedSend: { mid in
                                    Task { await vm.retryQueuedSend(mid) }
                                },
                                onDiscardQueuedSend: { mid in
                                    Task { await vm.discardQueuedSend(mid) }
                                },
                                onRemoveMessage: { mid in
                                    Task { await vm.removeMessage(detail.threadId, mid) }
                                },
                                onMarkAsSpam: { mid in
                                    #if !FAUNA_KIDS
                                    guard let client else { return }
                                    Task {
                                        await client.api.markMessageAsSpam(
                                            messageId: mid, body: msg.body, subject: msg.subjectLine)
                                    }
                                    #endif
                                },
                                linkPreviewImageURL: { vm.linkPreviewImageURL($0) },
                                onResolveLinkPreview: { url in
                                    #if !FAUNA_KIDS
                                    Task { await vm.resolveLinkPreview(url) }
                                    #endif
                                }
                            )
                            // Explicit `.id` for `scrollTo` below, which addresses views by
                            // their `.id()` modifier — separate from the ForEach's own
                            // `id: \.messageId` key, which only drives SwiftUI's row identity.
                            .id(msg.messageId)
                        }
                    }
                    .padding(12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                // Fires on first appearance AND whenever the selection changes (a
                // fresh mail-search hit while the thread is already open) — the
                // `.task(id:)` shape used throughout this codebase for exactly
                // that "on-appear-and-on-change" pairing.
                .task(id: detail.selectedMessageId) {
                    guard let target = detail.selectedMessageId else { return }
                    withAnimation {
                        scrollProxy.scrollTo(target, anchor: .center)
                    }
                }
                // Otherwise follow the newest message: on opening a thread and
                // whenever a genuinely new message is appended — never on a
                // same-message-set edit (a reaction, a delete, a reveal), and
                // never over a selected message, which owns the viewport above.
                // Linux's thread pane does the same (`views/conversations/
                // detail.rs`, `thread_switched || appended_new_message`). Without
                // it the `LazyVStack` never realizes a row that arrives below the
                // fold, so the newest message is neither seen nor laid out.
                .onChange(of: "\(detail.threadId)\u{1F}\(detail.messages.last?.messageId ?? "")", initial: true) { _, _ in
                    guard detail.selectedMessageId == nil,
                          let newest = detail.messages.last?.messageId else { return }
                    scrollProxy.scrollTo(newest, anchor: .bottom)
                }
            }
        }
    }

    private var composeBar: some View {
        DmComposeBar(
            compose: detail.compose,
            capabilities: detail.capabilities,
            replyPreviewText: replyPreviewText,
            onBodyChange: { vm.setComposeBody(detail.threadId, $0) },
            onSubjectChange: { vm.setComposeSubject(detail.threadId, $0) },
            onToggleTopic: { vm.toggleTopic(detail.threadId) },
            onCancelReply: { vm.clearReplyTo(detail.threadId) },
            onAddReplyRecipient: { vm.addReplyRecipient(detail.threadId, $0) },
            onRemoveReplyRecipient: { vm.removeReplyRecipient(detail.threadId, $0) },
            onAttachFile: { try vm.attachFile(detail.threadId, at: $0) },
            onAttachError: { vm.clientErrorMessage = $0 },
            onRemoveAttachment: { vm.removeAttachment(detail.threadId, at: $0) },
            onSend: { Task { await vm.send(detail.threadId) } }
        )
        .padding(12)
    }

    private var addParticipantPresented: Binding<Bool> {
        Binding(
            get: { vm.addParticipant != nil },
            set: { if !$0 { vm.cancelAddParticipant() } }
        )
    }
}
