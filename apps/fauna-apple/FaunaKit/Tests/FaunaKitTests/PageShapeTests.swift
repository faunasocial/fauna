import Testing
@testable import FaunaKit

/// `PageShape` is the pane-count rule ``ByClassSplit`` and the three-region
/// pages paint by (`docs/goal/ui/README.md` § Navigation model → *Page shape
/// per class*): one pane in compact, two in medium and expanded, a third in
/// large only where the page has one.

@Test func compactIsOnePanePushStack() {
    #expect(PageShape.of(.compact) == .pushStack)
    #expect(PageShape.of(.compact, hasThirdPane: true).paneCount == 1)
}

@Test func mediumAndExpandedAreTwoPanesEvenWithAThirdPane() {
    for cls in [LayoutClass.medium, .expanded] {
        #expect(PageShape.of(cls).paneCount == 2)
        // The third pane is pushed over the second below large.
        #expect(PageShape.of(cls, hasThirdPane: true).paneCount == 2)
    }
}

@Test func largeAddsTheThirdPaneOnlyWhereThePageHasOne() {
    #expect(PageShape.of(.large).paneCount == 2)
    #expect(PageShape.of(.large, hasThirdPane: true) == .threePanes)
    #expect(PageShape.of(.large, hasThirdPane: true).paneCount == 3)
}
