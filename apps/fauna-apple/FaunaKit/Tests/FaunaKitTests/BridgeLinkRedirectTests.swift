import Testing
import Foundation
@testable import FaunaKit

// A bridge link reply's `redirect_url` is the nest's word, so both apple sites
// that open it (`BridgeManagerVM.link`, `AccountSettingsVM.linkBluesky`) go
// through `BridgeLinkResponse.openRedirect`, which asks the shared
// `link_reply_safe_redirect_url` (https only; `bridges.md` § Link modes).
// The opener is injected so no case ever spawns a real browser.

private func reply(_ url: String?) -> BridgeLinkResponse {
    BridgeLinkResponse(linked: false, identity: nil, redirectUrl: url)
}

@Test func httpsRedirectIsOpened() {
    var opened: [URL] = []
    let refusal = reply("https://auth.example/authorize?x=1").openRedirect { opened.append($0) }
    #expect(refusal == nil)
    #expect(opened == [URL(string: "https://auth.example/authorize?x=1")!])
}

@Test(arguments: ["http://auth.example/x", "javascript:alert(1)", "file:///etc/passwd", "//auth.example/x"])
func nonHttpsRedirectIsRefusedAndNothingOpens(_ url: String) {
    var opened: [URL] = []
    let refusal = reply(url).openRedirect { opened.append($0) }
    #expect(refusal == L.bridges.unsafeRedirect)
    #expect(opened.isEmpty)
}

@Test func replyWithoutRedirectOpensNothingAndIsNotAnError() {
    var opened: [URL] = []
    let refusal = reply(nil).openRedirect { opened.append($0) }
    #expect(refusal == nil)
    #expect(opened.isEmpty)
}
