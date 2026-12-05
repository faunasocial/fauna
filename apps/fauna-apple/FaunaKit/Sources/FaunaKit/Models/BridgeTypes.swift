import Foundation

public struct BridgeInfo: Codable, Identifiable {
    public var id: String
    public let name: String
    public let available: Bool
    public let linked: Bool
    public let identity: BridgeIdentity?
    public let mode: String?
    public let settings: [BridgeSetting]
    public let supportsFollows: Bool
    /// The provider holds follow requests the user approves or refuses
    /// (bridges.md § Follow requests). FFI-only: not in `CodingKeys`, so a JSON
    /// decode leaves it false.
    public var supportsFollowRequests: Bool = false
    public let linkModes: [BridgeLinkMode]?
    /// The nest's own explanation when `provider.status()` errored — the
    /// degraded shape's `error` slot (bridges.md § Errors & edge cases). Was
    /// absent from this struct, so apple decoded the wire and threw the
    /// sentence away, leaving a user with a dead Link control and no reason.
    public let error: String?
    /// The glyph id a consented bridge app declared (`third-party.md` § the
    /// `bridge` block) — nil on a first-party row. Painted only through the
    /// shared `bridgeCardTitle` (`cardTitle`), never a Swift emoji map.
    /// FFI-only: not in `CodingKeys`, so a JSON decode leaves it nil.
    public var glyph: String? = nil

    enum CodingKeys: String, CodingKey {
        case id, name, available, linked, identity, mode, settings, error
        case supportsFollows = "supports_follows"
        case linkModes = "link_modes"
    }
}

public struct BridgeIdentity: Codable {
    public let label: String
    public let value: String
    public let display: String
}

public struct BridgeSetting: Codable, Identifiable {
    public var id: String { key }
    public let key: String
    public let label: String
    public let type: String
    public let value: AnyCodable
    public let options: [BridgeSettingOption]?
}

/// A `select` setting's paint and commit, the shape tui and linux share: the
/// control paints its options' LABELS whatever the wire type of their values,
/// shows the label of the option carrying the current value, and a chosen label
/// commits that option's own value — an integer stays an integer (the Bluesky
/// card's `write_through`: 0/1/2 labelled Disabled/Auto/Manual,
/// `bridges.md` § Cross-posting).
extension BridgeSetting {
    /// The labels the select paints, in option order.
    public var selectLabels: [String] { (options ?? []).map(\.label) }

    /// The label of the option whose value is the current value; a value no
    /// option carries shows as itself when it is a string, else as nothing.
    public var selectShownLabel: String {
        (options ?? []).first { $0.value.sameWireValue(as: value) }?.label
            ?? value.stringValue ?? ""
    }

    /// The wire value a chosen label commits: that option's own value; a choice
    /// no label names is sent as the string it is.
    public func selectWireValue(forLabel chosen: String) -> Any {
        (options ?? []).first { $0.label == chosen }?.value.value ?? chosen
    }
}

public struct BridgeSettingOption: Codable {
    public let value: AnyCodable
    public let label: String
}

public struct BridgeLinkMode: Codable, Identifiable {
    public var id: String { mode }
    public let mode: String
    public let label: String
    public let clientAction: String?
    public let platform: String?
    public let fields: [BridgeLinkField]

    enum CodingKeys: String, CodingKey {
        case mode, label, fields, platform
        case clientAction = "client_action"
    }
}

public struct BridgeLinkField: Codable, Identifiable {
    public var id: String { key }
    public let key: String
    public let label: String
    public let type: String
    public let placeholder: String?
}

public struct BridgeLinkResponse: Codable {
    public let linked: Bool
    public let identity: BridgeIdentity?
    public let redirectUrl: String?

    enum CodingKeys: String, CodingKey {
        case linked, identity
        case redirectUrl = "redirect_url"
    }
}

public struct BridgeFollow: Codable, Identifiable {
    public var id: String
    public let petname: String?
    public let createdAt: Int?

    enum CodingKeys: String, CodingKey {
        case id, petname
        case createdAt = "created_at"
    }
}

/// One pending follow request on a bridge (`display` is the line the row paints).
public struct BridgeFollowRequest: Identifiable, Equatable {
    public let id: String
    public let address: String
    public let name: String?
    public let display: String
}

/// Type-erased Codable wrapper for mixed JSON values.
public struct AnyCodable: Codable {
    public let value: Any

    public init(_ value: Any) { self.value = value }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let b = try? container.decode(Bool.self) { value = b }
        else if let i = try? container.decode(Int.self) { value = i }
        else if let d = try? container.decode(Double.self) { value = d }
        else if let s = try? container.decode(String.self) { value = s }
        else { value = "" }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        if let b = value as? Bool { try container.encode(b) }
        else if let i = value as? Int { try container.encode(i) }
        else if let d = value as? Double { try container.encode(d) }
        else if let s = value as? String { try container.encode(s) }
    }

    public var boolValue: Bool? { value as? Bool }
    public var stringValue: String? { value as? String }
    public var intValue: Int? { value as? Int }

    /// Whether two decoded values are the same JSON value (same type, same
    /// value) — the select's "which option is current" test.
    public func sameWireValue(as other: AnyCodable) -> Bool {
        switch (value, other.value) {
        case let (a as Bool, b as Bool): return a == b
        case let (a as Int, b as Int): return a == b
        case let (a as Double, b as Double): return a == b
        case let (a as String, b as String): return a == b
        default: return false
        }
    }
}
