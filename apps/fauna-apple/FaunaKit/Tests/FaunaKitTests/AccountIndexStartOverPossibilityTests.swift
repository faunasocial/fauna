import Foundation
import Testing
@testable import FaunaKit

// `launch_account_index_unreadable` — the apple leg of the shared start-over
// answer (`docs/goal/ui/README.md` § Offer only what is possible, rule 6; tui
// led). The view paints `account-index-reset-button` and
// `account-index-reset-confirm-button` from
// `accountIndexStartOverPossibility(refusal:)` and the reveal/confirm steps ask
// it first; the answer itself is pinned in `libs/fauna-launch-machine`.

/// A newer build's index is intact and an update restores it: no reset is
/// offered, so a start-over can never destroy what an update would restore.
@Test func accountIndexStartOverIsAbsentOnANewerBuildsIndex() {
    let newer = AccountIndexRefusal.newerBuild(indexV: 9, indexMin: 9, binV: 1)
    #expect(accountIndexStartOverPossibility(refusal: newer) == .absent)
    #expect(!accountIndexStartOverPossibility(refusal: newer).isShown)
}

/// A malformed index cannot be helped by an update: the documented floor is
/// offered.
@Test func accountIndexStartOverIsPossibleOnAMalformedIndex() {
    #expect(accountIndexStartOverPossibility(refusal: .malformed) == .possible)
    #expect(accountIndexStartOverPossibility(refusal: .malformed).isPossible)
}

/// The launch-recover and goal-select answers share the seam: nothing to
/// recover, or fewer than two candidates, is absent.
@Test func launchRecoverIsAbsentWithNoCustodiedBoxAndShownWithOne() {
    #expect(launchRecoverPossibility(custodiedBoxes: 0) == .absent)
    #expect(launchRecoverPossibility(custodiedBoxes: 1).isShown)
}
