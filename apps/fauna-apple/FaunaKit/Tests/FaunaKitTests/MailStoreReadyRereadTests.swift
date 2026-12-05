import Foundation
import Testing
@testable import FaunaKit

// The account-store edge's mail re-read on the apple apps
// (`docs/goal/ui/mail-settings.md` § Errors & edge cases, *Controls wait for
// their reads*): a first hydrate refused because the account store had not
// come up yet is read again the moment it does — the Mail & Calendar page's
// own hydrate, and the landing's mail read the rail's sub-page rows wait on —
// so waiting alone makes the enable toggle and the rows live. Only a read that
// has not resolved is read again: the machine's LIVE snapshot decides. One
// suite for macos and ios: both read the one FaunaKit `MailSettingsVM` and
// `MailUsableGate`. tui's twin is `store_ready_reread`.
//
// And a read still refused after that edge is read again at each store-change
// notice while no read has resolved: an app that is a plain reader/writer of a
// store the sync agent hosts has its reads refused not-ready until the agent's
// first listing lands, which can come after the edge, and that landing is a
// sibling's commit — the notice. macos can be that reader/writer: it provisions
// the sync agent, which holds the engine role whenever it hosts the store
// (`account-runtime-roles.md`, *The agent holds the role when present*). ios
// runs no agent (`apps/sync-agent.md`, iOS stays app-side), so there the app is
// normally the role's holder and the notice finds the read resolved — the one
// FaunaKit wiring serves both. tui's twin is `App::store_changed_settings_ops`.

private func mailSnapshot(read: Bool) -> MailSettingsSnapshot {
    MailSettingsSnapshot(
        enabled: false,
        caldavEnabled: false,
        carddavEnabled: false,
        servesWebdavSet: false,
        credentialManagementReachable: false,
        servingEnabled: true,
        mailUnavailableHere: false,
        read: read,
        credentials: [],
        pendingRotation: nil,
        mua: MuaInstructions(
            imapHost: "", imapPort: 0, smtpHost: "", smtpPort: 0,
            caldavHost: "", caldavPort: 0, webdavUrl: "", domain: "",
            usernameFormat: "", authMechanism: ""
        ),
        status: .idle,
        error: nil
    )
}

/// A mail machine whose store is not up until `storeUp` is set: a hydrate
/// before then is refused not-ready and leaves the snapshot unread, as the
/// shared machine does after the ledger-ready wait.
private final class StoreGatedMailMachine: MailSettingsMachine, @unchecked Sendable {
    var storeUp = false
    private(set) var hydrates = 0
    private var resolved = false

    init(read: Bool = false) {
        resolved = read
        super.init(noHandle: .init())
    }

    required init(unsafeFromHandle handle: UInt64) {
        fatalError("a scripted fake is never lifted from Rust")
    }

    override func hydrate() async throws {
        hydrates += 1
        guard storeUp else { throw FfiError.General(msg: L.common.needsNest) }
        resolved = true
    }

    override func snapshot() -> MailSettingsSnapshot { mailSnapshot(read: resolved) }
}

@Suite @MainActor struct MailStoreReadyRereadTests {
    // MARK: The Mail & Calendar page

    @Test func aRefusedVisitHydrateIsReadAgainWhenTheStoreComesUp() async {
        let machine = StoreGatedMailMachine()
        let vm = MailSettingsVM()
        vm.machine = machine
        await vm.hydrate()
        #expect(vm.snapshot?.read == false)
        #expect(vm.enableAnswer == readPossibility(read: .pending))

        machine.storeUp = true
        await vm.rereadIfUnread()
        #expect(machine.hydrates == 2)
        #expect(vm.snapshot?.read == true)
        #expect(vm.enableAnswer == .possible)
    }

    @Test func aResolvedReadIsNotReadTwice() async {
        let machine = StoreGatedMailMachine(read: true)
        let vm = MailSettingsVM()
        vm.machine = machine
        await vm.rereadIfUnread()
        #expect(machine.hydrates == 0)
    }

    @Test func aPageWithNoMachineReadsNothing() async {
        let vm = MailSettingsVM()
        await vm.rereadIfUnread()
        #expect(vm.snapshot == nil)
    }

    // MARK: The landing's mail read (the mail-usable gate)

    @Test func theLandingsRefusedReadIsReadAgainWhenTheStoreComesUp() async {
        let machine = StoreGatedMailMachine()
        let gate = MailUsableGate()
        gate.machine = machine
        gate.machineApi = APIClient(nodeUrl: URL(string: "https://nest.invalid")!)
        await gate.refresh(api: gate.machineApi!)
        #expect(gate.answer == mailUsableUnread())

        machine.storeUp = true
        await gate.rereadIfUnread()
        #expect(machine.hydrates == 2)
        #expect(gate.answer.reasonText == L.mailSettings.usableNeedsMailOn)
    }

    @Test func aGateThatNeverReadOrHasResolvedReadsNothing() async {
        let never = MailUsableGate()
        await never.rereadIfUnread()
        #expect(never.answer == mailUsableUnread())

        let machine = StoreGatedMailMachine(read: true)
        let gate = MailUsableGate()
        gate.machine = machine
        gate.machineApi = APIClient(nodeUrl: URL(string: "https://nest.invalid")!)
        await gate.rereadIfUnread()
        #expect(machine.hydrates == 0)
    }

    // MARK: The store-change notice (the agent's first listing after the edge)

    @Test func aReadStillRefusedAfterTheEdgeIsReadAgainAtTheNextNotice() async {
        let machine = StoreGatedMailMachine()
        let vm = MailSettingsVM()
        vm.machine = machine
        await vm.hydrate()
        // The store-ready edge: the agent has not listed yet, still refused.
        await vm.rereadIfUnread()
        #expect(machine.hydrates == 2)
        #expect(vm.enableAnswer == readPossibility(read: .pending))

        // The agent's first listing lands — a sibling's commit, the notice.
        machine.storeUp = true
        await vm.rereadIfUnread()
        #expect(machine.hydrates == 3)
        #expect(vm.enableAnswer == .possible)

        // A later notice reads nothing: a resolved read is never read again.
        await vm.rereadIfUnread()
        #expect(machine.hydrates == 3)
    }

    @Test func theGatesWatchReadsAnUnresolvedLandingAtTheNoticeAndThenStops() async {
        let notice = StoreChangeNotice()
        let machine = StoreGatedMailMachine()
        let gate = MailUsableGate()
        gate.machine = machine
        gate.machineApi = APIClient(nodeUrl: URL(string: "https://nest.invalid")!)
        await gate.refresh(api: gate.machineApi!)
        gate.watchStore(notice)

        // Wait for the gate's whole pass, not the fake's counter: `hydrate()`
        // runs off the main actor and counts before the gate repaints.
        notice.deliverReady()
        await settle { machine.hydrates == 2 && !gate.refreshing }
        #expect(machine.hydrates == 2)
        #expect(gate.answer == mailUsableUnread())

        machine.storeUp = true
        notice.deliver()
        await settle { machine.hydrates == 3 && !gate.refreshing }
        #expect(machine.hydrates == 3)
        #expect(gate.answer.reasonText == L.mailSettings.usableNeedsMailOn)

        notice.deliver()
        for _ in 0..<50 { await Task.yield() }
        #expect(machine.hydrates == 3)
        gate.unwatchStore()
    }

    @Test func anUnwatchedGateReadsNothingAtTheNotice() async {
        let notice = StoreChangeNotice()
        let machine = StoreGatedMailMachine()
        let gate = MailUsableGate()
        gate.machine = machine
        gate.machineApi = APIClient(nodeUrl: URL(string: "https://nest.invalid")!)
        gate.watchStore(notice)
        gate.unwatchStore()
        machine.storeUp = true
        notice.deliver()
        notice.deliverReady()
        for _ in 0..<50 { await Task.yield() }
        #expect(machine.hydrates == 0)
    }

    // MARK: The edge itself

    @Test func theStoreReadyEdgeDrivesItsWatchAndNotTheNotice() async {
        let notice = StoreChangeNotice()
        var ready = 0
        var changed = 0
        let readyWatch = notice.watchReady { ready += 1 }
        let changeWatch = notice.watch { changed += 1 }
        notice.deliverReady()
        for _ in 0..<20 { await Task.yield() }
        #expect(ready == 1)
        #expect(changed == 0)
        notice.deliver()
        for _ in 0..<20 { await Task.yield() }
        #expect(ready == 1)
        #expect(changed == 1)
        readyWatch.cancel()
        changeWatch.cancel()
    }
}

/// Yield the main actor until `done` holds (a watch's pass hops twice before
/// it reads), bounded so a broken wiring fails its `#expect` rather than hangs.
@MainActor private func settle(_ done: () -> Bool) async {
    for _ in 0..<500 where !done() { await Task.yield() }
}
