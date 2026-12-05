#if !FAUNA_KIDS
import Foundation
import Testing
@testable import FaunaKit

// nest_retire — the apple leg of the shared retry / force-server / back
// answers (`docs/goal/ui/README.md` § Offer only what is possible, rule 6; tui
// led). `NestRetireView` paints the three buttons from `NestRetireVM`'s
// `*Possibility`, which are the machine's own; the "run stopped on a failed
// step" and "offer standing" states need a nest and are pinned in
// `libs/fauna-onboarding-machine`. These cover the Swift seam.

private func retire() -> NestRetireMachine {
    NestRetireMachine(
        candidateDomains: [], currentIpv4: nil, heldDnsProviderIds: [],
        heldDnsCredsJson: [], providerBaseUrl: nil, dohBaseUrl: nil
    )
}

/// A fresh machine has not run: nothing to retry, no force-server offer, and
/// leaving is offered (the credentials state's back).
@Test func freshRetireMachineOffersBackAndNeitherRetryNorForceServer() {
    let m = retire()
    #expect(m.retryPossibility() == .absent)
    #expect(m.forceServerPossibility() == .absent)
    #expect(m.backPossibility() == .possible)
}

/// No machine yet: the page paints nothing from it, and the gestures refuse.
@Test @MainActor func retireVMWithNoMachineOffersNothing() {
    let vm = NestRetireVM()
    #expect(vm.retryPossibility == .absent)
    #expect(vm.forceServerPossibility == .absent)
    #expect(vm.backPossibility == .absent)
}
#endif
