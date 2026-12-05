import Testing
import Foundation
@testable import FaunaKit

// A bridge `select` setting paints its options' labels and commits the chosen
// option's own wire value — tui's and linux's shape (`bridges.md` § Bridge
// settings). The Bluesky card's `write_through` carries integer values 0/1/2,
// which a string-only read painted as no option at all.

@Suite struct BridgeSelectSettingTests {
    private func writeThrough(_ current: Int) -> BridgeSetting {
        BridgeSetting(
            key: "write_through", label: "Cross-posting", type: "select",
            value: AnyCodable(current),
            options: [
                BridgeSettingOption(value: AnyCodable(0), label: "Disabled"),
                BridgeSettingOption(value: AnyCodable(1), label: "Auto"),
                BridgeSettingOption(value: AnyCodable(2), label: "Manual"),
            ])
    }

    @Test func integerOptionsPaintTheirLabels() {
        let s = writeThrough(0)
        #expect(s.selectLabels == ["Disabled", "Auto", "Manual"])
        #expect(s.selectShownLabel == "Disabled")
        #expect(writeThrough(1).selectShownLabel == "Auto")
    }

    @Test func aChosenLabelCommitsTheOptionsIntegerValue() {
        let wire = writeThrough(0).selectWireValue(forLabel: "Auto")
        #expect(wire as? Int == 1)
        #expect(ffiCborValue(from: wire) == .integer(v: 1))
    }

    @Test func stringOptionsStayStrings() {
        let s = BridgeSetting(
            key: "default_visibility", label: "Visibility", type: "select",
            value: AnyCodable("public"),
            options: [
                BridgeSettingOption(value: AnyCodable("public"), label: "PUBLIC"),
                BridgeSettingOption(value: AnyCodable("unlisted"), label: "UNLISTED"),
            ])
        #expect(s.selectShownLabel == "PUBLIC")
        #expect(s.selectWireValue(forLabel: "UNLISTED") as? String == "unlisted")
    }

    @Test func aValueNoOptionCarriesShowsAsItsString() {
        let s = BridgeSetting(
            key: "k", label: "K", type: "select", value: AnyCodable("other"),
            options: [BridgeSettingOption(value: AnyCodable("a"), label: "A")])
        #expect(s.selectShownLabel == "other")
        #expect(s.selectWireValue(forLabel: "nope") as? String == "nope")
    }

    @Test func wireValueEqualityIsTyped() {
        #expect(AnyCodable(1).sameWireValue(as: AnyCodable(1)))
        #expect(!AnyCodable(1).sameWireValue(as: AnyCodable("1")))
        #expect(!AnyCodable(true).sameWireValue(as: AnyCodable(1)))
    }
}
